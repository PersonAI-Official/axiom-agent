<script setup lang="ts">
import { ref, computed, watch, onMounted, onUnmounted } from 'vue'
import {
    LayoutDashboard,
    LayoutGrid,
    Server,
    Database,
    Boxes,
    CalendarClock,
    ScanSearch,
    Archive,
    ScrollText,
    TriangleAlert,
    BarChart3,
    TrendingUp,
    CircleDot,
    Network,
    Menu,
    Plus,
    MessageSquare,
    Search,
    Sparkles,
    Settings,
    Terminal,
    Coins,
    Palette,
    LogOut,
    ChevronRight,
    Check,
    Pin,
    Pencil,
    ListFilter,
} from 'lucide-vue-next'
import apiList from '@/api/apiList'
import { ElMessage, ElMessageBox } from 'element-plus'
import { isMock } from '@/mock'
import { useRouter, useRoute } from 'vue-router'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import type opsApi from '@/api/moudels/ops'
import type serverAuthApi from '@/api/moudels/serverAuth'
import type updaterApi from '@/api/moudels/updater'
import type configApi from '@/api/moudels/config'
import type { OpsGatewayStatus } from '@/api/moudels/ops'
import type { ServerAuthAccountInfo } from '@/api/moudels/serverAuth'
import { useOpsNavStore, type OpsPage } from '../stores/nav'
import { useOpsChatStore } from '../stores/chat'
import { useOpsConfigStore, pageAllowed } from '../stores/config'
import { parseMetricTime } from '../stores/servers'
import { useSkinStore } from '@/config/pinia/skin'
import { usePersonAiStore } from '../stores/personAi'
import {
    formatShortcut,
    matchesShortcut,
    parseShortcutConfig,
    SHORTCUT_ACTIONS,
    shortcutBindings,
    shortcutBindingsRevision,
    setShortcutBindings,
    type ShortcutAction,
} from '../stores/keyboardShortcuts'
import { isMenuPinned, loadPinnedMenu, pinnedMenuKeys, togglePinnedMenuItem } from '../stores/pinnedMenu'
import { formatFullTime, formatTime } from '../meta'
import type { ChatSession } from '../types'
import { runWidgetAnnotate } from '../composables/useWidgetAnnotate'
import { usePersonAiLogin } from '../composables/usePersonAiLogin'
import SystemIntroTip from './SystemIntroTip.vue'
import { attachTableScroll } from '../composables/useTableScroll'
import { attachWheelRescue } from '@/utils/wheelRescue'

const router = useRouter()
const route = useRoute()
const opsNav = useOpsNavStore()
const chat = useOpsChatStore()
const opsConfig = useOpsConfigStore()
const skinStore = useSkinStore()
const personAi = usePersonAiStore()
const { startLogin: startPersonAiLogin } = usePersonAiLogin()
// 使用等级初始加载失败（如启动时后端忙）时菜单会一直停留在 basic 裁剪态：
// 路由变化时重拉（ensureLoaded 成功后短路，无额外开销），失败自动重试
watch(
    () => route.fullPath,
    () => {
        void opsConfig.ensureLoaded()
    },
)
const showMoreMenu = ref(false)
const showUserMenu = ref(false)
const showSkinSubmenu = ref(false)
const $api = apiList as { ops: typeof opsApi; serverAuth: typeof serverAuthApi; updater: typeof updaterApi; config: typeof configApi }

// 当前积分展示：登录后展示剩余积分，按 万/亿 换算避免过长显示
const creditsText = computed(() => {
    if (!account.value) return ''
    const tokens = Number(account.value.remainingTokens) || 0
    if (tokens >= 1e8) return `${(tokens / 1e8).toFixed(2)}亿`
    if (tokens >= 1e4) return `${(tokens / 1e4).toFixed(2)}万`
    return tokens.toLocaleString(undefined, { maximumFractionDigits: 2 })
})

// 点击用户卡片菜单项：进入「我的积分」页（积分使用情况 / 每日签到 / 消耗记录）
function openCreditsPage() {
    showUserMenu.value = false
    router.push({ name: 'ops-credits' })
}

// 用户菜单关闭时同步收起皮肤二级菜单
watch(showUserMenu, (open) => {
    if (!open) showSkinSubmenu.value = false
})

// 二级皮肤菜单：前 3 个已安装皮肤，点击直接应用
const menuSkins = computed(() => skinStore.installedSkins.slice(0, 3))

const gateway = ref<OpsGatewayStatus | null>(null)
const account = ref<ServerAuthAccountInfo | null>(null)
const appVersion = ref('')

const lastSampleText = computed(() =>
    gateway.value?.lastSampleTime
        ? `最近采样 ${formatFullTime(parseMetricTime(gateway.value.lastSampleTime))}`
        : '暂无采样数据'
)

// 当前登录用户名与头像首字母
const userName = computed(() => {
    if (!personAi.enabled) return '本地模式'
    return account.value?.username || (personAi.loggedIn ? '已登录' : '未登录')
})
const userInitial = computed(() => {
    const name = account.value?.username?.trim()
    if (!name) return 'U'
    return name.charAt(0).toUpperCase()
})
const userAvatarUrl = computed(() => account.value?.avatarUrl || '')

// 主菜单项（Quest 列表上方）
const mainMenuItems = [
    { key: 'dashboard', label: '运维仪表盘', icon: LayoutDashboard },
    { key: 'servers', label: '服务器管理', icon: Server },
    { key: 'datasources', label: '数据源管理', icon: Database },
    { key: 'schedule', label: '自动化', icon: CalendarClock },
]

// 更多菜单项
const moreMenuItems = [
    { key: 'resources', label: '中间件与应用', icon: Boxes },
    { key: 'topology', label: '依赖拓扑', icon: Network },
    { key: 'board', label: '看板管理', icon: LayoutGrid },
    { key: 'skillTools', label: '技能与工具', icon: Sparkles },
    { key: 'scan', label: '危险扫描', icon: ScanSearch },
    { key: 'backup', label: '文件备份', icon: Archive },
    { key: 'audit', label: '审计日志', icon: ScrollText },
    { key: 'alerts', label: '全部告警', icon: TriangleAlert },
    { key: 'trends', label: '趋势分析', icon: TrendingUp },
    { key: 'reports', label: '报表中心', icon: BarChart3 },
    { key: 'graph', label: '图谱记忆', icon: Network },
    { key: 'collectLog', label: '采集日志', icon: Terminal },
]

const isMoreMenuActive = computed(() =>
    visibleMoreMenuItems.value.some((item) => item.key === opsNav.activePage)
)

// 按使用等级过滤菜单（等级不足的页面不渲染入口；chat/settings 为全等级基础能力）
const visibleMainMenuItems = computed(() =>
    mainMenuItems.filter((item) => pageAllowed(opsConfig.usageLevel, item.key))
)
const visibleMoreMenuItems = computed(() =>
    moreMenuItems.filter((item) => pageAllowed(opsConfig.usageLevel, item.key))
)

// 固定的「更多菜单」项：渲染在「自动化」之后，等级不足时同样裁剪
const pinnedMenuItems = computed(() =>
    pinnedMenuKeys.value
        .map((key) => moreMenuItems.find((item) => item.key === key))
        .filter((item): item is (typeof moreMenuItems)[number] =>
            Boolean(item) && pageAllowed(opsConfig.usageLevel, item!.key)),
)
// 主菜单展示项 = 原主菜单项 + 固定在「自动化」之后的更多菜单项
const displayMainMenuItems = computed(() => {
    const items = [...visibleMainMenuItems.value]
    const pinned = pinnedMenuItems.value
    if (!pinned.length) return items
    const anchor = items.findIndex((item) => item.key === 'schedule')
    return anchor < 0
        ? [...items, ...pinned]
        : [...items.slice(0, anchor + 1), ...pinned, ...items.slice(anchor + 1)]
})
function toggleMenuPin(key: string) {
    togglePinnedMenuItem(key)
}

async function refreshGateway() {
    try {
        gateway.value = await $api.ops.gatewayStatus()
    } catch {
        // 查询失败保持上一次状态
    }
}

async function refreshAccount() {
    if (!personAi.loggedIn) {
        account.value = null
        return
    }
    try {
        account.value = await $api.serverAuth.getAccountInfo()
    } catch {
        // 未登录或查询失败保持上一次状态
        account.value = null
    }
}

// 网页登录在后台完成时同步刷新用户卡片（用户名 / 积分），无需重启应用
watch(
    () => personAi.loggedIn,
    (loggedIn) => {
        if (loggedIn) void refreshAccount()
        else account.value = null
    },
)

// ---- Quest 列表操作 ----
async function newSession() {
    if (creatingSession) return
    creatingSession = true
    try {
        // 新会话不自动绑定任何服务器：绑定必须由用户在会话右上角显式选择。
        // 旧实现把「列表首条服务器」（后端按 create_time DESC，实为最新接入的那台）
        // 写进新会话，用户没选过却已绑定，智能体据此操作时会被当成「绑定跳变」。
        await chat.newSession([], '新会话')
        opsNav.go('chat')
    } finally {
        creatingSession = false
    }
}

let creatingSession = false

/** 会话标题上限：与后端 `chat_commands.rs:171` `OPS_CHAT_SESSION_TITLE_MAX_CHARS` 一致（60 个字符，按 Unicode 码点计） */
const SESSION_TITLE_MAX_CHARS = 60

/**
 * 重命名会话（用户备注名）。
 *
 * - 默认值 = 当前标题；空/纯空白与超长在**客户端**先拦下并提示，**不发命令**；
 * - 成功后由 store 就地更新标题（不整页重载），失败按后端逐字文案提示（不吞错）。
 * - 标题是用户资产：渠道入站只推进 update_time，不会覆盖这里改的名字。
 */
async function renameSession(s: ChatSession) {
    let title: string
    try {
        const { value } = await ElMessageBox.prompt('输入新的会话名称（渠道消息不会覆盖该备注名）', '重命名会话', {
            confirmButtonText: '确定',
            cancelButtonText: '取消',
            inputValue: s.title,
            inputValidator: (v: string) => {
                const t = v.trim()
                if (!t) return '名称不能为空'
                const len = [...t].length
                if (len > SESSION_TITLE_MAX_CHARS) {
                    return `名称过长：最多 ${SESSION_TITLE_MAX_CHARS} 个字符，当前 ${len} 个`
                }
                return true
            },
        })
        title = value.trim()
    } catch {
        return // 用户取消
    }
    if (title === s.title) return
    try {
        await chat.renameSession(s.id, title)
        ElMessage.success('已重命名')
    } catch (e) {
        // 真实模式：invoke 层 `handleBusinessError` 已统一弹出后端逐字文案，这里不重复弹；
        // mock 模式：`invokeCommand` 短路到 handleMockCommand、不经过错误提示层，
        // 因此这里补弹一次，保证「不吞错」在 mock 回归下同样可验。
        if (isMock) ElMessage.error(e instanceof Error ? e.message : String(e))
    }
}

/** 会话筛选（task-80 ~ task-82）：三标签条已收进标题栏这个按钮 —— 弹层内「会话 / 渠道 / 自动化」
 *  三项各自独立勾选，列表显示**已勾类别的并集**（默认只勾「会话」⇒ 只显示普通会话；全不勾⇒空列表）；
 *  「归档」＝显示已归档。**偏离默认状态**（勾了渠道/自动化，或取消勾了「会话」）时按钮高亮，
 *  让用户知道列表为何被筛过（语义与判定见 store 的 `viewKinds` / `matchesSessionView`）。 */
const hasViewFilter = computed(
    () => chat.viewKinds.channel || chat.viewKinds.automation || !chat.viewKinds.normal
)

/** 激活中的渠道会话不可归档：与后端 400 文案逐字一致（含「发送 /新会话」指引） */
const ACTIVE_CHANNEL_ARCHIVE_BLOCKED = '激活中的渠道会话不能归档；如需开启新会话，请在渠道内发送 /新会话'

/** 会话项 tooltip：激活中的渠道会话说明「不可归档」及出路，其余照旧（双击归档/恢复） */
function archiveHint(s: ChatSession): string {
    if (chat.isActiveSession(s.id)) return '激活中：不能归档（在渠道内发送 /新会话 可开启新会话）'
    return s.archived ? '双击恢复会话' : '双击归档会话'
}

/**
 * 双击会话：归档 / 恢复。
 *
 * - **激活中的渠道会话**：入口即禁用 —— 客户端直接按后端逐字文案提示并**不下发命令**
 *   （后端同样拒绝：`ops_chat_session_archive` 返回 code 400）；
 * - 后端仍返回 400（竞态：前端元信息过期）时把 `Error.message` 逐字透出，不吞错。
 */
async function onSessionDblClick(s: ChatSession) {
    if (chat.isActiveSession(s.id)) {
        ElMessage.warning(ACTIVE_CHANNEL_ARCHIVE_BLOCKED)
        return
    }
    try {
        await chat.toggleArchive(s.id)
    } catch (e) {
        // 真实模式：invoke 层 `handleBusinessError` 已统一弹出后端逐字文案，这里不重复弹；
        // mock 模式：`invokeCommand` 短路到 handleMockCommand、不经过错误提示层，补弹一次。
        if (isMock) ElMessage.error(e instanceof Error ? e.message : String(e))
    }
}

async function loadKeyboardShortcuts() {
    const revision = shortcutBindingsRevision
    try {
        const configs = await $api.config.getConfigList()
        const shortcutConfig = Array.isArray(configs)
            ? configs.find((item) => item.configKey === 'keyboardShortcuts')
            : undefined
        if (revision === shortcutBindingsRevision) {
            setShortcutBindings(parseShortcutConfig(shortcutConfig?.configValue))
        }
    } catch {
        // 配置读取失败时继续使用默认快捷键
    }
}

function shortcutHint(action: ShortcutAction): string | null {
    const binding = shortcutBindings.value[action]
    return binding ? formatShortcut(binding) : null
}

function onGlobalShortcut(event: KeyboardEvent) {
    if (event.repeat) return
    const target = event.target
    if (target instanceof Element && target.closest('[data-shortcut-recorder="true"]')) return
    if (document.querySelector('.intro-layer, .ops-modal-mask, .ops-drawer-mask, .el-overlay, .gen-mask, .capacity-mask, [role="dialog"]')) return

    const editableTarget = target instanceof Element
        && Boolean(target.closest('input, textarea, select, [contenteditable="true"], [role="textbox"]'))
    const action = SHORTCUT_ACTIONS.find(({ id }) => {
        const binding = shortcutBindings.value[id]
        if (!binding || (editableTarget && binding.alt)) return false
        return matchesShortcut(event, binding)
    })
    if (!action) return

    event.preventDefault()
    if (action.id === 'newSession') {
        void newSession()
        return
    }
    if (action.id === 'settings') {
        openSettings()
        return
    }
    handleMenuSelect(action.id as Exclude<ShortcutAction, 'newSession' | 'settings'>)
}

// 点击会话：选中并切换到对话运维页
async function selectSession(id: string) {
    await chat.select(id)
    opsNav.go('chat')
}

// ---- 菜单 ----
function handleMenuSelect(key: string) {
    showMoreMenu.value = false
    opsNav.go(key as OpsPage)
}

// 点击用户卡片切换弹出菜单
function toggleUserMenu() {
    showUserMenu.value = !showUserMenu.value
    if (showUserMenu.value) {
        void refreshAccount()
        // 刷新二级皮肤菜单数据
        skinStore.loadInstalledSkins().catch(() => {})
    }
}

// 点击用户卡片菜单项：打开系统配置路由页
function openSettings() {
    showUserMenu.value = false
    router.push({ name: 'ops-settings' })
}

// 未登录时从用户菜单直接发起 Person-AI 网页登录（与设置-模型页共用同一会话）
async function handleMenuLogin() {
    showUserMenu.value = false
    if (await startPersonAiLogin()) {
        ElMessage.info('已打开浏览器，请完成 Person-AI 授权')
    }
}

// 点击用户卡片菜单项：打开图谱记忆页
function openGraph() {
    showUserMenu.value = false
    opsNav.go('graph')
}

// 点击二级菜单“更多皮肤”：进入设置-皮肤页
function openSkinSettings() {
    showUserMenu.value = false
    showSkinSubmenu.value = false
    router.push({ name: 'ops-settings', query: { tab: 'skin' } }).catch(() => {})
}

// 点击二级菜单皮肤项：直接应用该皮肤
async function applyMenuSkin(id: string) {
    showUserMenu.value = false
    showSkinSubmenu.value = false
    try {
        await skinStore.activate(id)
        ElMessage.success('皮肤已应用')
    } catch {
        // invokeCommand 已弹出错误提示
    }
}

// 点击用户卡片菜单项：退出登录（与关于页退出一致）
function handleMenuLogout() {
    showUserMenu.value = false
    void handleLogoutClientAuth()
}

const handleLogoutClientAuth = async () => {
    try {
        await $api.serverAuth.logout()
        await personAi.ensureLoaded(true)
        account.value = null
        ElMessage.success('已退出 Person-AI 登录')
    } catch (error: any) {
        ElMessage.error(error?.msg || error?.message || '退出 Person-AI 登录失败')
    }
}

// 点击外部关闭下拉菜单
function onDocClick(e: MouseEvent) {
    const target = e.target as HTMLElement
    if (!target.closest('.more-menu-wrap') && !target.closest('.user-menu-wrap')) {
        showMoreMenu.value = false
        showUserMenu.value = false
    }
}

let gatewayTimer: ReturnType<typeof setInterval> | undefined
let unlistenAuthInvalidated: UnlistenFn | undefined
let unlistenWidgetAnnotate: UnlistenFn | undefined
let detachTableScroll: (() => void) | undefined
let detachWheelRescue: (() => void) | undefined

/** 应用重新可见（从后台切回 / 手机发完消息回到桌面）→ 会话列表对账一次 */
function onVisibilityChange() {
    if (document.visibilityState === 'visible') chat.scheduleSessionRefresh('visibility')
}

onMounted(() => {
    void listen('server-auth-invalidated', () => {
        ElMessage.warning('Person-AI 登录已失效，请重新登录')
        void personAi.ensureLoaded(true).then(() => {
            account.value = null
        })
    }).then((unlisten) => { unlistenAuthInvalidated = unlisten })
    // 桌面独立窗口内的组件批注：选中元素后经全局事件回主窗口，走统一批注流程
    void listen('ops-widget-annotate', (e) => {
        const p = e.payload as Parameters<typeof runWidgetAnnotate>[0] | undefined
        if (p?.widgetId && p?.selection) void runWidgetAnnotate(p)
    }).then((unlisten) => { unlistenWidgetAnnotate = unlisten })
    refreshGateway()
    void personAi.ensureLoaded().then(() => refreshAccount())
    void loadKeyboardShortcuts()
    $api.updater.getAppVersion().then((v) => (appVersion.value = v)).catch(() => {})
    gatewayTimer = setInterval(refreshGateway, 60_000)
    document.addEventListener('click', onDocClick)
    document.addEventListener('keydown', onGlobalShortcut)
    // 从后台/手机回到桌面应用时对账一次会话列表：渠道 `/新会话`、渠道首条入站等
    // 外部改动不经过前端 API，回到应用这一下正是用户期待看到最新列表的时刻
    document.addEventListener('visibilitychange', onVisibilityChange)
    // 使用等级：驱动菜单裁剪（读取失败缺省 advanced）
    opsConfig.ensureLoaded()
    // 固定到主菜单的「更多菜单」项：从 localStorage 恢复（幂等）
    loadPinnedMenu()
    // 默认加载 Quest 列表（init 内部幂等，进入 ChatPage 时不会重复初始化）
    void chat.init().catch(() => {})
    // 表格横向滚动：滚轮转横向 + 按住拖拽平移（滚动条样式见 style/ops.scss）
    detachTableScroll = attachTableScroll()
    // 滚轮兜底：某些区域 wheel 被 preventDefault 却无人滚动（死区），补上最近可滚动祖先的滚动
    detachWheelRescue = attachWheelRescue()
})
onUnmounted(() => {
    unlistenAuthInvalidated?.()
    unlistenWidgetAnnotate?.()
    detachTableScroll?.()
    detachWheelRescue?.()
    if (gatewayTimer) clearInterval(gatewayTimer)
    document.removeEventListener('click', onDocClick)
    document.removeEventListener('keydown', onGlobalShortcut)
    document.removeEventListener('visibilitychange', onVisibilityChange)
})
</script>

<template>
  <div class="ops-root ops-shell">
    <!-- 打开应用后的系统介绍弹窗 -->
    <SystemIntroTip />

    <!-- 侧边栏 -->
    <aside class="sidebar">
      <!-- 品牌 -->
      <div class="sidebar-brand">
        <span class="brand-mark">A</span>
        <h1 class="brand-title">Axiom Agent</h1>
        <span v-if="appVersion" class="brand-version">v{{ appVersion }}</span>
      </div>

      <!-- 功能菜单 -->
      <nav class="menu-nav">
        <template v-for="item in displayMainMenuItems" :key="item.key">
          <div class="menu-item-wrap">
            <button
              class="menu-item"
              :class="{ 'menu-item--active': opsNav.activePage === item.key }"
              @click="handleMenuSelect(item.key)"
            >
              <component :is="item.icon" :size="15" :stroke-width="1.75" />
              <span class="menu-item-label">{{ item.label }}</span>
              <span v-if="shortcutHint(item.key as ShortcutAction)" class="shortcut-hint">{{ shortcutHint(item.key as ShortcutAction) }}</span>
            </button>
            <!-- 已固定的主菜单项渲染本按钮（未固定项不渲染，行为不变）；task-88：
                 可见性由 CSS 统一为"仅 hover / 键盘 focus"（已固定也**不再常驻**），点击行为与写值不变。 -->
            <button
              v-if="isMenuPinned(item.key)"
              type="button"
              class="menu-pin-btn menu-pin-btn--active"
              :title="`取消固定「${item.label}」`"
              :aria-label="`取消固定「${item.label}」`"
              aria-pressed="true"
              @click.stop="toggleMenuPin(item.key)"
            >
              <Pin :size="12" :stroke-width="1.75" />
            </button>
          </div>
        </template>
        <div class="more-menu-wrap">
          <button
            class="menu-item"
            :class="{ 'menu-item--active': isMoreMenuActive }"
            @click.stop="showMoreMenu = !showMoreMenu"
          >
            <Menu :size="15" :stroke-width="1.75" />
            <span>更多菜单</span>
          </button>
          <Transition name="ops-fade">
            <div v-if="showMoreMenu" class="more-dropdown">
              <div v-for="item in visibleMoreMenuItems" :key="item.key" class="dropdown-row">
                <button
                  class="dropdown-item"
                  :class="{ 'dropdown-item--active': opsNav.activePage === item.key }"
                  @click="handleMenuSelect(item.key)"
                >
                  <component :is="item.icon" :size="15" :stroke-width="1.75" />
                  <span class="dropdown-item-label">{{ item.label }}</span>
                  <span v-if="shortcutHint(item.key as ShortcutAction)" class="shortcut-hint">{{ shortcutHint(item.key as ShortcutAction) }}</span>
                </button>
                <!-- 更多菜单项：固定/取消固定的钉子。task-88：无论是否已固定，都只在行 hover / 键盘 focus 时显示，
                   移出即隐藏（点击行为与 localStorage 写值不变）。 -->
                <button
                  type="button"
                  class="menu-pin-btn"
                  :class="{ 'menu-pin-btn--active': isMenuPinned(item.key) }"
                  :title="isMenuPinned(item.key) ? `取消固定「${item.label}」` : `固定到主菜单「${item.label}」`"
                  :aria-label="isMenuPinned(item.key) ? `取消固定「${item.label}」` : `固定到主菜单「${item.label}」`"
                  :aria-pressed="isMenuPinned(item.key) ? 'true' : 'false'"
                  @click.stop="toggleMenuPin(item.key)"
                >
                  <Pin :size="12" :stroke-width="1.75" />
                </button>
              </div>
            </div>
          </Transition>
        </div>
      </nav>

      <!-- Quest 列表 -->
      <nav class="nav">
        <div class="quest-head">
          <span class="ops-mono-tag nav-label">Quest 列表</span>
          <div class="quest-head-actions">
            <!-- 会话筛选（task-80 ~ task-82）：原三标签条（会话/排查/渠道）收进这里 ——
                 第一组三项平级：`会话`（**默认勾选**）、`渠道`、`自动化`，列表＝已勾类别的并集
                 （默认只勾「会话」⇒ 只显示普通会话；全不勾 ⇒ 空列表）；
                 「归档」＝显示已归档。偏离默认状态时按钮高亮。
                 行样式（task-81）：**无复选框方框**，整行可点，选中时**行尾打勾 ✓**。
                 注：注释放在 el-popover 外层，#reference 槽内只保留一个根元素（ElOnlyChild 要求）。 -->
            <el-popover
              placement="bottom-end"
              trigger="click"
              :width="168"
              popper-class="session-filter-popover"
            >
              <template #reference>
                <button
                  class="head-icon-btn"
                  :class="{ 'head-icon-btn--active': hasViewFilter }"
                  title="会话筛选"
                >
                  <ListFilter :size="13" />
                </button>
              </template>
              <!-- 该组不带标题（task-81）：直接列出会话 / 渠道 / 自动化（task-82 加回「会话」，排最前） -->
              <div class="session-filter-group">
                <button
                  type="button"
                  class="session-filter-item"
                  :class="{ 'session-filter-item--checked': chat.viewKinds.normal }"
                  @click="chat.setViewKind('normal', !chat.viewKinds.normal)"
                >
                  <span class="session-filter-label">会话</span>
                  <Check v-if="chat.viewKinds.normal" :size="12" class="session-filter-check" />
                </button>
                <button
                  type="button"
                  class="session-filter-item"
                  :class="{ 'session-filter-item--checked': chat.viewKinds.channel }"
                  @click="chat.setViewKind('channel', !chat.viewKinds.channel)"
                >
                  <span class="session-filter-label">渠道</span>
                  <Check v-if="chat.viewKinds.channel" :size="12" class="session-filter-check" />
                </button>
                <button
                  type="button"
                  class="session-filter-item"
                  :class="{ 'session-filter-item--checked': chat.viewKinds.automation }"
                  @click="chat.setViewKind('automation', !chat.viewKinds.automation)"
                >
                  <span class="session-filter-label">自动化</span>
                  <Check v-if="chat.viewKinds.automation" :size="12" class="session-filter-check" />
                </button>
              </div>
              <div class="session-filter-group">
                <div class="session-filter-title">归档</div>
                <button
                  type="button"
                  class="session-filter-item"
                  :class="{ 'session-filter-item--checked': chat.showArchived }"
                  @click="chat.showArchived = !chat.showArchived"
                >
                  <span class="session-filter-label">显示已归档</span>
                  <Check v-if="chat.showArchived" :size="12" class="session-filter-check" />
                </button>
              </div>
            </el-popover>
            <button class="head-icon-btn head-icon-btn--accent" title="新建会话" @click="newSession">
              <Plus :size="13" />
            </button>
          </div>
        </div>

        <!-- 会话搜索框（task-74：位于标题栏下方；task-80 去掉标签条后仍在此位置）。
             与下方会话列表同为 `.nav` 的 flex 兄弟，自身只有 padding: 0 4px、无 margin，
             纵向间距由 `.nav` 的 row-gap 统一提供。 -->
        <div class="session-search">
          <div class="session-search-inner">
            <Search :size="12" class="session-search-icon" />
            <input
              v-model="chat.keyword"
              class="ops-input ops-mono session-search-input"
              placeholder="搜索会话…"
            />
          </div>
        </div>

        <div class="session-list">
          <!-- 每行 = 会话按钮 + 兄弟「重命名」按钮：**不把 button 嵌进 button**（非法 HTML），
               会话按钮本身保持原样，重命名入口悬浮显示在行右侧 -->
          <div v-for="s in chat.visibleSessions" :key="s.id" class="session-row" :data-session-id="s.id">
            <button
              class="session-item"
              :class="{
                'session-item--active': s.id === chat.currentId,
                'session-item--archived': s.archived,
              }"
              :title="archiveHint(s)"
              @click="selectSession(s.id)"
              @dblclick="onSessionDblClick(s)"
            >
              <div class="session-title-row">
                <MessageSquare :size="11" :class="s.isResponding ? 'ops-tone-ok' : 'ops-text-faint'" />
                <span class="ops-mono session-title">{{ s.title }}</span>
                <!-- 激活中的渠道会话：不可归档（唯一长期会话） -->
                <span v-if="chat.isActiveSession(s.id)" class="session-active-tag" data-session-active>激活中</span>
                <Archive v-if="s.archived" :size="11" class="session-archive-icon" />
              </div>
              <span class="ops-mono-tag session-time">{{ formatTime(s.updatedAt) }}</span>
            </button>
            <button
              class="session-rename"
              type="button"
              title="重命名会话"
              aria-label="重命名会话"
              data-session-rename
              @click.stop="renameSession(s)"
            >
              <Pencil :size="11" />
            </button>
          </div>
          <div v-if="!chat.visibleSessions.length" class="ops-mono-tag session-empty">
            {{ chat.keyword ? '无匹配会话' : '暂无会话' }}
          </div>
        </div>
      </nav>

      <!-- 底部：当前用户 + 网关状态 -->
      <div class="sidebar-foot">
        <div class="user-menu-wrap">
          <div class="user-card user-card--clickable" title="用户菜单" @click.stop="toggleUserMenu">
            <span class="user-avatar">
              <img v-if="userAvatarUrl" :src="userAvatarUrl" :alt="userName" @error="account && (account.avatarUrl = null)" />
              <span v-else>{{ userInitial }}</span>
            </span>
            <div class="user-meta">
              <span class="ops-mono user-name">{{ userName }}</span>
              <span class="ops-mono-tag user-status">
                <CircleDot :size="11" :class="personAi.loggedIn ? 'ops-tone-ok ops-animate-breathe' : ''" />
                {{ personAi.loggedIn ? '已登录' : (personAi.enabled ? '待登录' : '本地模式') }}
              </span>
            </div>
            <Settings :size="15" class="user-settings-icon" />
          </div>
          <Transition name="ops-fade">
            <div v-if="showUserMenu" class="user-dropdown">
              <button
                v-if="personAi.has('credits')"
                class="dropdown-item"
                :disabled="!personAi.loggedIn"
                @click="openCreditsPage"
              >
                <Coins :size="15" :stroke-width="1.75" />
                <span>获取积分</span>
                <span class="dropdown-item-value">{{ personAi.loggedIn ? creditsText : '登录后可用' }}</span>
              </button>
              <button class="dropdown-item" @click="openGraph">
                <Network :size="15" :stroke-width="1.75" />
                <span>图谱记忆</span>
              </button>
              <div
                class="skin-menu-wrap"
                @mouseenter="showSkinSubmenu = true"
                @mouseleave="showSkinSubmenu = false"
              >
                <button class="dropdown-item" @click.stop="showSkinSubmenu = !showSkinSubmenu">
                  <Palette :size="15" :stroke-width="1.75" />
                  <span>皮肤</span>
                  <ChevronRight :size="13" class="skin-menu-arrow" />
                </button>
                <Transition name="ops-fade">
                  <div v-if="showSkinSubmenu" class="skin-submenu">
                    <button
                      v-for="skin in menuSkins"
                      :key="skin.id"
                      class="dropdown-item"
                      :disabled="!!skin.error"
                      :title="skin.error || skin.name"
                      @click="applyMenuSkin(skin.id)"
                    >
                      <Check
                        :size="15"
                        :stroke-width="1.75"
                        class="skin-check"
                        :class="{ 'skin-check--hidden': skin.id !== skinStore.activeSkinId }"
                      />
                      <span>{{ skin.name }}</span>
                    </button>
                    <button class="dropdown-item" @click="openSkinSettings">
                      <Palette :size="15" :stroke-width="1.75" />
                      <span>更多皮肤</span>
                    </button>
                  </div>
                </Transition>
              </div>
              <button class="dropdown-item" @click="openSettings">
                <Settings :size="15" :stroke-width="1.75" />
                <span>设置</span>
                <span v-if="shortcutHint('settings')" class="shortcut-hint">{{ shortcutHint('settings') }}</span>
              </button>
              <button
                v-if="personAi.enabled && !personAi.loggedIn"
                class="dropdown-item"
                @click="handleMenuLogin"
              >
                <LogOut :size="15" :stroke-width="1.75" />
                <span>登录 Person-AI</span>
              </button>
              <button v-if="personAi.loggedIn" class="dropdown-item" @click="handleMenuLogout">
                <LogOut :size="15" :stroke-width="1.75" />
                <span>退出 Person-AI</span>
              </button>
            </div>
          </Transition>
        </div>
        <div class="gateway-card">
          <div class="gateway-status">
            <CircleDot :size="13" class="ops-tone-ok ops-animate-breathe" />
            <span class="ops-mono-tag ops-text-soft">
              在线 {{ gateway ? `${gateway.onlineServers}/${gateway.totalServers}` : '-/-' }} 台
            </span>
          </div>
          <div class="ops-mono gateway-addr">{{ lastSampleText }}</div>
        </div>
      </div>
    </aside>

    <!-- 主内容：按路由切换页面 -->
    <main class="main ops-bg-grid">
      <div class="main-inner" :class="{ 'main-inner--page': opsNav.activePage !== 'chat' }">
        <router-view v-slot="{ Component }">
          <keep-alive include="OpsChatPage">
            <component
              :is="Component"
              @close="opsNav.go('chat')"
              @logout="handleLogoutClientAuth"
            />
          </keep-alive>
        </router-view>
      </div>
    </main>
  </div>
</template>

<style scoped lang="scss">
.ops-shell {
  display: flex;
  flex: 1;
  min-height: 0;
  height: 100%;
  overflow: hidden;
}

.sidebar {
  display: flex;
  width: 240px;
  flex-shrink: 0;
  flex-direction: column;
  border-right: 1px solid var(--app-line-dark);
  background: var(--app-white);
}

.sidebar-brand {
  display: flex;
  align-items: center;
  gap: 10px;
  height: 56px;
  padding: 0 16px;
  border-bottom: 1px solid var(--app-line-dark);
  flex-shrink: 0;
}

.brand-mark {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  border-radius: var(--app-radius-xs);
  background: var(--app-text);
  color: var(--app-white);
  font-size: 13px;
  font-weight: 700;
  line-height: 1;
  flex-shrink: 0;
  user-select: none;
}

.brand-title {
  font-size: 15px;
  font-weight: 600;
  letter-spacing: -0.01em;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  margin: 0;
}

.brand-version {
  font-size: 11px;
  font-weight: 400;
  color: var(--app-text-tertiary);
  white-space: nowrap;
  flex-shrink: 0;
  user-select: none;
}

.menu-nav {
  flex-shrink: 0;
  padding: 8px 12px 12px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  border-bottom: 1px solid var(--app-line-dark);
}

.menu-item {
  display: flex;
  width: 100%;
  align-items: center;
  gap: 10px;
  border: 1px solid transparent;
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 8px 10px;
  font-size: 13px;
  color: var(--app-text-soft);
  cursor: pointer;
  transition: background 0.15s, color 0.15s;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }

  &--active {
    background: rgba(var(--app-accent-rgb), 0.1);
    color: var(--app-accent);
  }
}

.shortcut-hint {
  margin-left: auto;
  color: var(--app-text-tertiary);
  font-size: 12px;
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

.menu-item-label,
.dropdown-item-label {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  text-align: left;
}

.menu-item-wrap {
  position: relative;
}

.dropdown-row {
  position: relative;
}

// 包裹层内的按钮为钉子让出右侧空间（不改全局 .menu-item / .dropdown-item 的 padding）
.menu-item-wrap .menu-item {
  padding-right: 30px;
}

.dropdown-row .dropdown-item {
  padding-right: 32px;
}

.menu-pin-btn {
  position: absolute;
  right: 4px;
  top: 50%;
  transform: translateY(-50%);
  display: grid;
  place-items: center;
  width: 22px;
  height: 22px;
  padding: 0;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  color: var(--app-pin-color);
  cursor: pointer;
  opacity: 0;
  pointer-events: none;
  transition: opacity 0.15s, color 0.15s, background 0.15s;

  &:hover {
    background: var(--app-pin-bg-hover);
    color: var(--app-pin-color-hover);
  }

  &--active {
    // task-88：已固定的钉子也**不再常驻** —— 可见性一律只由 hover / focus 决定（见下方规则），
    // 这里只保留"已固定"的状态表现（强调色 + 实心图标）；鼠标移出即恢复不可见。
    color: var(--app-pin-color-active);

    svg {
      fill: currentColor;
    }

    // 固定态 hover 保持强调色：避免 .menu-pin-btn:hover 覆盖 --active 的强调色
    &:hover {
      color: var(--app-pin-color-active);
    }
  }
}

/* 可见性规则（task-88）：同一行（主菜单项 / 更多菜单项）hover 或键盘 focus 时才显示钉子；
   与"是否已固定"无关 —— 已固定与未固定都是 hover 前不可见、hover 后可见、移出后恢复不可见。
   钉子本身绝对定位（right: 4px），行内已预留右侧 padding，因此显示/隐藏不会挤动标题或其它图标。 */
.menu-item-wrap:hover .menu-pin-btn,
.menu-item-wrap:focus-within .menu-pin-btn,
.dropdown-row:hover .menu-pin-btn,
.dropdown-row:focus-within .menu-pin-btn,
.menu-pin-btn:focus-visible {
  opacity: 1;
  pointer-events: auto;
}

/* 无 hover 能力的设备（触摸）：没有 hover 状态可依赖，钉子保持可见可点，否则无法操作；
   桌面端仍严格"仅 hover / 键盘 focus 时可见"。 */
@media (hover: none) {
  .menu-pin-btn {
    opacity: 1;
    pointer-events: auto;
  }
}

.nav {
  flex: 1;
  min-height: 0;
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  overflow: hidden;
}

.quest-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 4px;
  flex-shrink: 0;
}

.nav-label {
  color: var(--app-text-tertiary);
}

.quest-head-actions {
  display: flex;
  align-items: center;
  gap: 4px;
}

.head-icon-btn {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--app-text-tertiary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
  }

  &--accent {
    color: var(--app-accent);
  }

  &--active {
    color: var(--app-accent);
    background: rgba(var(--app-accent-rgb), 0.1);
  }
}

.session-search {
  flex-shrink: 0;
  padding: 0 4px;
}

/* 会话筛选下拉（task-80 / task-81）：三标签条已收进标题栏按钮，这里给分组标题与选项一点间距，
   与 OPS 面板既有控件的观感一致（12px 字号 / tertiary 标题）。
   task-81：选项行**没有复选框方框** —— 整行可点，左侧文字、**选中时行尾打勾 ✓**。 */
.session-filter-group {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 2px 0;

  & + & {
    border-top: 1px solid var(--app-line-dark);
    margin-top: 4px;
    padding-top: 6px;
  }
}

.session-filter-title {
  padding: 2px 0 4px;
  color: var(--app-text-tertiary);
  font-size: 12px;
}

/* 选项行：整行可点，hover 有底色；选中＝accent 文字 + 行尾 ✓ */
.session-filter-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
  height: 24px;
  padding: 0 6px;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--app-text-secondary);
  font-size: 12px;
  text-align: left;
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text-primary);
  }

  &--checked {
    color: var(--app-accent);
  }
}

.session-filter-label {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.session-filter-check {
  flex: none;
}

/* 「激活中」标识：当前渠道会话（唯一长期会话），不可归档 */
.session-active-tag {
  flex: none;
  padding: 0 4px;
  border-radius: 4px;
  background: rgba(var(--app-accent-rgb), 0.14);
  color: var(--app-accent);
  font-size: 10px;
  line-height: 14px;
}

.session-search-inner {
  position: relative;
}

.session-search-icon {
  position: absolute;
  left: 10px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--app-text-tertiary);
  pointer-events: none;
}

.session-search-inner .session-search-input {
  height: 28px;
  padding: 0 10px 0 28px;
  font-size: 12px;
  line-height: 28px;
  box-sizing: border-box;
  width: 100%;
}

.session-list {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 4px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.session-empty {
  padding: 16px 0;
  text-align: center;
  color: var(--app-text-tertiary);
}

/* 会话行：容纳「会话按钮 + 重命名按钮」，重命名入口绝对定位在右侧、悬浮/聚焦时显示 */
.session-row {
  position: relative;
  display: flex;
}

.session-rename {
  position: absolute;
  top: 6px;
  right: 6px;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 18px;
  height: 18px;
  padding: 0;
  border: 0;
  border-radius: var(--app-radius-xs);
  background: transparent;
  color: var(--app-text-tertiary);
  cursor: pointer;
  opacity: 0;
  transition: opacity 0.2s, color 0.2s, background 0.2s;

  &:hover {
    color: var(--app-accent);
    background: var(--app-bg-hover);
  }
}

.session-row:hover .session-rename,
.session-rename:focus-visible {
  opacity: 1;
}

.session-item {
  display: flex;
  width: 100%;
  flex-direction: column;
  gap: 4px;
  border: 1px solid transparent;
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 8px 10px;
  text-align: left;
  cursor: pointer;
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }

  &--active {
    background: rgba(var(--app-accent-rgb), 0.1);
    border-color: rgba(var(--app-accent-rgb), 0.25);

    .session-title {
      color: var(--app-accent);
    }
  }

  &--archived {
    opacity: 0.55;
  }
}

.session-archive-icon {
  flex-shrink: 0;
  color: var(--app-text-tertiary);
  margin-left: auto;
}

.session-title-row {
  display: flex;
  align-items: center;
  gap: 6px;
}

.session-title {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--app-text-soft);
}

.session-time {
  padding-left: 17px;
  color: var(--app-text-tertiary);
}

.sidebar-foot {
  flex-shrink: 0;
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  border-top: 1px solid var(--app-line-dark);
}

.user-card {
  display: flex;
  align-items: center;
  gap: 10px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 8px 10px;

  &--clickable {
    cursor: pointer;
    transition: border-color 0.2s, background 0.2s;

    &:hover {
      border-color: rgba(var(--app-accent-rgb), 0.4);
      background: var(--app-bg-hover);
    }
  }
}

.user-menu-wrap {
  position: relative;
}

.user-dropdown {
  position: absolute;
  bottom: calc(100% + 8px);
  left: 0;
  min-width: 180px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-white);
  box-shadow: 0 4px 16px rgba(0, 0, 0, 0.12);
  padding: 6px;
  z-index: 100;
}

.dropdown-item-value {
  margin-left: auto;
  font-size: 12px;
  font-weight: 600;
  color: var(--app-accent);
}

.user-avatar {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 30px;
  height: 30px;
  flex-shrink: 0;
  border-radius: 50%;
  background: rgba(var(--app-accent-rgb), 0.12);
  border: 1px solid rgba(var(--app-accent-rgb), 0.3);
  color: var(--app-accent);
  font-size: 13px;
  font-weight: 700;
  line-height: 1;
  user-select: none;
  overflow: hidden;

  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
}

.user-meta {
  display: flex;
  flex: 1;
  min-width: 0;
  flex-direction: column;
  gap: 2px;
}

.user-settings-icon {
  flex-shrink: 0;
  color: var(--app-text-tertiary);
  transition: color 0.2s;

  .user-card--clickable:hover & {
    color: var(--app-accent);
  }
}

.user-name {
  font-size: 13px;
  font-weight: 600;
  color: var(--app-text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.user-status {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  color: var(--app-text-tertiary);
}

.gateway-card {
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 12px;
}

.gateway-status {
  display: flex;
  align-items: center;
  gap: 8px;
}

.gateway-addr {
  margin-top: 6px;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.more-menu-wrap {
  position: relative;
}

.more-dropdown {
  position: absolute;
  top: 0;
  left: calc(100% + 8px);
  min-width: 160px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-white);
  box-shadow: 0 4px 16px rgba(0, 0, 0, 0.12);
  padding: 6px;
  z-index: 100;
}

.dropdown-item {
  display: flex;
  width: 100%;
  align-items: center;
  gap: 10px;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 8px 10px;
  font-size: 13px;
  color: var(--app-text-soft);
  cursor: pointer;
  transition: background 0.15s, color 0.15s;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }

  &:disabled {
    opacity: 0.5;
    cursor: not-allowed;

    &:hover {
      background: transparent;
      color: var(--app-text-soft);
    }
  }

  &--active {
    background: rgba(var(--app-accent-rgb), 0.1);
    color: var(--app-accent);
  }
}

.skin-menu-wrap {
  position: relative;
}

.skin-menu-arrow {
  margin-left: auto;
  color: var(--app-text-tertiary);
}

.skin-submenu {
  position: absolute;
  left: calc(100% + 6px);
  bottom: 0;
  min-width: 150px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-white);
  box-shadow: 0 4px 16px rgba(0, 0, 0, 0.12);
  padding: 6px;
  z-index: 101;
}

.skin-check {
  flex-shrink: 0;
  color: var(--app-accent);

  &--hidden {
    opacity: 0;
  }
}

.main {
  flex: 1;
  overflow: hidden;
}

.main-inner {
  margin: 0 auto;
  max-width: 1400px;
  padding: 16px 24px;
  height: 100%;
  box-sizing: border-box;

  &--page {
    overflow-y: auto;
  }
}

.ops-fade-enter-active,
.ops-fade-leave-active {
  transition: opacity 0.2s ease;
}
.ops-fade-enter-from,
.ops-fade-leave-to {
  opacity: 0;
}
</style>
