import { ref } from 'vue'

export type ShortcutAction =
    | 'newSession'
    | 'settings'
    | 'dashboard'
    | 'servers'
    | 'datasources'
    | 'resources'
    | 'topology'
    | 'schedule'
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

export interface ShortcutBinding {
    code: string
    meta: boolean
    ctrl: boolean
    alt: boolean
    shift: boolean
}

export type ShortcutModifiers = Pick<ShortcutBinding, 'meta' | 'ctrl' | 'alt' | 'shift'>

export type ShortcutMap = Record<ShortcutAction, ShortcutBinding | null>

export const SHORTCUT_ACTIONS: { id: ShortcutAction; label: string; group: 'main' | 'more' | 'session' }[] = [
    { id: 'newSession', label: '新建会话', group: 'session' },
    { id: 'settings', label: '打开设置', group: 'more' },
    { id: 'board', label: '看板管理', group: 'more' },
    { id: 'dashboard', label: '运维仪表盘', group: 'main' },
    { id: 'servers', label: '服务器管理', group: 'main' },
    { id: 'datasources', label: '数据源管理', group: 'main' },
    { id: 'schedule', label: '自动化', group: 'main' },
    { id: 'resources', label: '中间件与应用', group: 'more' },
    { id: 'topology', label: '依赖拓扑', group: 'more' },
    { id: 'skillTools', label: '技能与工具', group: 'more' },
    { id: 'scan', label: '危险扫描', group: 'more' },
    { id: 'backup', label: '文件备份', group: 'more' },
    { id: 'audit', label: '审计日志', group: 'more' },
    { id: 'alerts', label: '全部告警', group: 'more' },
    { id: 'trends', label: '趋势分析', group: 'more' },
    { id: 'reports', label: '报表中心', group: 'more' },
    { id: 'graph', label: '图谱记忆', group: 'more' },
    { id: 'collectLog', label: '采集日志', group: 'more' },
]

export function isMacPlatform() {
    if (typeof navigator === 'undefined') return false
    return /Mac|iPhone|iPad|iPod/i.test(`${navigator.platform} ${navigator.userAgent}`)
}

function createDefaultShortcuts(): ShortcutMap {
    const primary = isMacPlatform() ? { meta: true, ctrl: false } : { meta: false, ctrl: true }
    const unbound = Object.fromEntries(SHORTCUT_ACTIONS.map(({ id }) => [id, null])) as ShortcutMap
    return {
        ...unbound,
        newSession: { code: 'KeyN', ...primary, alt: false, shift: false },
        settings: { code: 'Comma', ...primary, alt: false, shift: false },
        dashboard: { code: 'Digit1', ...primary, alt: false, shift: false },
        servers: { code: 'Digit2', ...primary, alt: false, shift: false },
        datasources: { code: 'Digit3', ...primary, alt: false, shift: false },
        schedule: { code: 'Digit4', ...primary, alt: false, shift: false },
    }
}

export const shortcutBindings = ref<ShortcutMap>(createDefaultShortcuts())
export let shortcutBindingsRevision = 0

export function setShortcutBindings(bindings: ShortcutMap) {
    shortcutBindings.value = bindings
    shortcutBindingsRevision += 1
}

export function defaultShortcutMap(): ShortcutMap {
    return createDefaultShortcuts()
}

export function normalizeShortcutMap(value: unknown): ShortcutMap {
    const defaults = createDefaultShortcuts()
    if (!value || typeof value !== 'object' || Array.isArray(value)) return defaults
    const input = value as Record<string, unknown>
    const result = { ...defaults }
    for (const { id } of SHORTCUT_ACTIONS) {
        if (!(id in input)) continue
        const binding = input[id]
        if (binding === null) {
            result[id] = null
            continue
        }
        if (!binding || typeof binding !== 'object') continue
        const candidate = binding as Record<string, unknown>
        if (typeof candidate.code !== 'string' || !isSupportedCode(candidate.code)) continue
        const meta = candidate.meta === true
        const ctrl = candidate.ctrl === true
        const alt = candidate.alt === true
        if (!meta && !ctrl && !alt) continue
        result[id] = {
            code: candidate.code,
            meta,
            ctrl,
            alt,
            shift: candidate.shift === true,
        }
    }
    return result
}

export function parseShortcutConfig(value?: string | null): ShortcutMap {
    if (!value) return defaultShortcutMap()
    try {
        return normalizeShortcutMap(JSON.parse(value))
    } catch {
        return defaultShortcutMap()
    }
}

export function isSupportedCode(code: string) {
    return /^Key[A-Z]$/.test(code) || /^Digit[0-9]$/.test(code) || code === 'Comma'
}

export function shortcutKey(binding: ShortcutBinding) {
    return [binding.code, binding.meta, binding.ctrl, binding.alt, binding.shift].join(':')
}

export function duplicateShortcutAction(bindings: ShortcutMap): ShortcutAction | null {
    const seen = new Map<string, ShortcutAction>()
    for (const { id } of SHORTCUT_ACTIONS) {
        const binding = bindings[id]
        if (!binding) continue
        const key = shortcutKey(binding)
        const previous = seen.get(key)
        if (previous) return previous
        seen.set(key, id)
    }
    return null
}

export function formatShortcut(binding: ShortcutBinding | null) {
    if (!binding) return '未设置'
    const mac = isMacPlatform()
    const parts: string[] = []
    if (binding.meta) parts.push(mac ? '⌘' : 'Meta')
    if (binding.ctrl) parts.push(mac ? '⌃' : 'Ctrl')
    if (binding.alt) parts.push(mac ? '⌥' : 'Alt')
    if (binding.shift) parts.push(mac ? '⇧' : 'Shift')
    const key = binding.code === 'Comma' ? ',' : binding.code.replace(/^Key/, '').replace(/^Digit/, '')
    parts.push(key)
    return parts.join(mac ? '' : '+')
}

export function remainingShortcutKeys(binding: ShortcutBinding | null, pressed: ShortcutModifiers): string | null {
    if (!binding || !Object.values(pressed).some(Boolean)) return null
    if (pressed.meta && !binding.meta) return null
    if (pressed.ctrl && !binding.ctrl) return null
    if (pressed.alt && !binding.alt) return null
    if (pressed.shift && !binding.shift) return null
    return formatShortcut({
        ...binding,
        meta: binding.meta && !pressed.meta,
        ctrl: binding.ctrl && !pressed.ctrl,
        alt: binding.alt && !pressed.alt,
        shift: binding.shift && !pressed.shift,
    })
}

export function matchesShortcut(event: KeyboardEvent, binding: ShortcutBinding) {
    return event.code === binding.code
        && event.metaKey === binding.meta
        && event.ctrlKey === binding.ctrl
        && event.altKey === binding.alt
        && event.shiftKey === binding.shift
}
