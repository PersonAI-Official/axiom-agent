import { ref } from 'vue'

/**
 * 「更多菜单」固定项：把常用页面从下拉里「钉」到主菜单「自动化」之后，支持随时取消固定。
 *
 * 设计约束：
 * - 只保存 key 数组，文案/图标/路由仍由 OpsShell 的更多菜单定义提供，避免两处维护同一份清单；
 * - 顺序即固定先后顺序（新固定的追加到末尾），取消固定只移除该项、其余顺序不变；
 * - 使用等级裁剪（pageAllowed）不在此处处理：等级不足时页面入口本就不渲染，由消费方过滤。
 */
export type PinnableMenuKey =
    | 'resources'
    | 'topology'
    | 'board'
    | 'skillTools'
    | 'scan'
    | 'backup'
    | 'audit'
    | 'alerts'
    | 'trends'
    | 'reports'
    | 'graph'
    | 'collectLog'

/** 可固定项全集：读写校验用，防止历史脏数据或跨版本 key 渗入 */
export const PINNABLE_MENU_KEYS: PinnableMenuKey[] = [
    'resources',
    'topology',
    'board',
    'skillTools',
    'scan',
    'backup',
    'audit',
    'alerts',
    'trends',
    'reports',
    'graph',
    'collectLog',
]

/** 本地持久化 key（沿用 axiom.* 命名约定） */
export const PINNED_MENU_STORAGE_KEY = 'axiom.opsMoreMenuPinned'

const pinnableKeySet = new Set<string>(PINNABLE_MENU_KEYS)

/** 已固定的更多菜单项，按固定先后排序（模块级 ref：与 keyboardShortcuts 同风格，无需 Pinia 注册） */
export const pinnedMenuKeys = ref<PinnableMenuKey[]>([])

export function isPinnableMenuKey(value: unknown): value is PinnableMenuKey {
    return typeof value === 'string' && pinnableKeySet.has(value)
}

/** 归一化任意输入：过滤非法项、去重、保留原顺序 */
export function normalizePinnedMenuKeys(value: unknown): PinnableMenuKey[] {
    if (!Array.isArray(value)) return []
    const result: PinnableMenuKey[] = []
    for (const item of value) {
        if (!isPinnableMenuKey(item) || result.includes(item)) continue
        result.push(item)
    }
    return result
}

/** 解析持久化字符串：非法 JSON / 非数组一律视为「未固定」 */
export function parsePinnedMenuConfig(value?: string | null): PinnableMenuKey[] {
    if (!value) return []
    try {
        return normalizePinnedMenuKeys(JSON.parse(value))
    } catch {
        return []
    }
}

/** 从 localStorage 恢复固定项（幂等，可安全重复调用；无 localStorage 环境直接跳过） */
export function loadPinnedMenu(): void {
    try {
        pinnedMenuKeys.value = parsePinnedMenuConfig(localStorage.getItem(PINNED_MENU_STORAGE_KEY))
    } catch {
        // 读取失败（隐私模式 / 存储被禁用）保持当前值
    }
}

/** 写入 localStorage；写失败只影响下次启动的记忆，不影响本次会话 */
function persistPinnedMenu(): void {
    try {
        localStorage.setItem(PINNED_MENU_STORAGE_KEY, JSON.stringify(pinnedMenuKeys.value))
    } catch {
        // 忽略写入失败
    }
}

export function isMenuPinned(key: string): boolean {
    return pinnedMenuKeys.value.includes(key as PinnableMenuKey)
}

/** 固定：非法 key 或已固定则忽略，新项追加到末尾（即「自动化」之后的固定顺序） */
export function pinMenuItem(key: string): boolean {
    if (!isPinnableMenuKey(key) || isMenuPinned(key)) return false
    pinnedMenuKeys.value = [...pinnedMenuKeys.value, key]
    persistPinnedMenu()
    return true
}

/** 取消固定：返回是否确实移除了该项 */
export function unpinMenuItem(key: string): boolean {
    if (!isMenuPinned(key)) return false
    pinnedMenuKeys.value = pinnedMenuKeys.value.filter((item) => item !== key)
    persistPinnedMenu()
    return true
}

/** 切换固定状态，返回切换后的状态（true = 已固定） */
export function togglePinnedMenuItem(key: string): boolean {
    return isMenuPinned(key) ? !unpinMenuItem(key) : pinMenuItem(key)
}