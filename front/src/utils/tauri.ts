/**
 * Tauri 桌面环境工具
 *
 * 提供 Tauri 环境检测、systemId 管理和窗口操作能力。
 * 不启动任何 HTTP 服务，所有后端通信通过 Tauri IPC (invoke/listen) 完成。
 *
 * Mock 模式：VITE_MOCK=true 时强制视为浏览器环境，跳过 Tauri 检测。
 */

import { isMock } from '@/mock'

// 检测是否在 Tauri 桌面环境中运行（Mock 模式下强制为 false）
export const isTauri = !isMock && '__TAURI_INTERNALS__' in window

/**
 * 桌面端运行时就绪 Promise。
 *
 * - Tauri 环境：在获取到 systemId 后 resolve；
 * - 浏览器环境：立即 resolve。
 *
 * 供 App 等待页与路由守卫使用，确保后端就绪后再渲染页面或发起 API 请求。
 */
let desktopReadyResolve!: () => void
export const desktopReadyPromise: Promise<void> = new Promise((resolve) => {
    desktopReadyResolve = resolve
})
if (!isTauri) {
    // 浏览器环境无需等待后端启动，直接就绪
    desktopReadyResolve()
}

/** 标记桌面端运行时就绪 */
export function markDesktopReady(): void {
    desktopReadyResolve()
}

/** 缓存的 systemId（避免重复 invoke） */
let cachedSystemId = ''

/**
 * 获取 systemId（通过 Tauri invoke 从 Rust 端读取）
 *
 * @returns systemId 字符串
 */
export async function getSystemId(): Promise<string> {
    if (cachedSystemId) return cachedSystemId

    if (isTauri) {
        const { invokeCommand } = await import('@/utils/invoke')
        cachedSystemId = await invokeCommand<string>('get_system_id')
    }
    return cachedSystemId
}

/**
 * 获取已缓存的 systemId（同步）
 *
 * 需在 `getSystemId()` 完成后调用。未初始化时返回空字符串。
 */
export function getCachedSystemId(): string {
    return cachedSystemId
}

/**
 * 设置缓存的 systemId（供新窗口从主窗口 URL 参数快速初始化）
 */
export function setCachedSystemId(id: string): void {
    cachedSystemId = id
}

/**
 * 原生目录选择对话框（仅 Tauri 环境）
 *
 * 用于选择技能目录；通过 Tauri 异步文件对话框选择本地磁盘路径。
 * 浏览器环境下返回 null，由调用方回退到手动输入。
 *
 * @returns 选中的目录绝对路径，或 null（用户取消/浏览器环境）
 */
export async function selectDirectory(): Promise<string | null> {
    if (!isTauri) return null

    const { open } = await import('@tauri-apps/plugin-dialog')
    const result = await open({
        directory: true,
        multiple: false,
        title: '选择技能目录',
    })
    return typeof result === 'string' ? result : null
}

/**
 * 选择技能导入压缩包（仅 Tauri 环境，过滤 .zip）
 *
 * 浏览器环境下返回 null，由调用方提示不可用。
 *
 * @returns 选中的 zip 文件绝对路径，或 null（用户取消/浏览器环境）
 */
export async function selectSkillImportFile(): Promise<string | null> {
    if (!isTauri) return null

    const { open } = await import('@tauri-apps/plugin-dialog')
    const result = await open({
        multiple: false,
        filters: [{ name: '技能压缩包', extensions: ['zip'] }],
    })
    return typeof result === 'string' ? result : null
}

/**
 * 打开外部 URL
 *
 * - Tauri 环境：优先调用 Rust 命令 `open_external_url`（拉起独立系统进程打开，
 *   规避 opener 插件在异步线程上 `ShellExecuteExW` 静默失败的问题），
 *   失败时回退到 `tauri-plugin-opener`
 * - 浏览器环境：使用 `window.open` 打开新标签页
 *
 * @param url 要打开的 URL
 * @param windowName 浏览器环境下传给 `window.open` 的窗口名
 * @returns 浏览器环境返回 `Window` 引用；Tauri 环境返回 `null`
 */
export async function openExternalUrl(url: string, windowName?: string): Promise<Window | null> {
    if (isTauri) {
        try {
            const { invokeRaw } = await import('@/utils/invoke')
            const res = await invokeRaw<boolean>('open_external_url', { url })
            if (res?.code !== 200) {
                throw new Error(res?.msg || '打开系统浏览器失败')
            }
            return null
        } catch (error) {
            // 旧版后端没有该命令时回退到插件，避免直接不可用
            console.warn('[openExternalUrl] Rust 命令打开失败，回退到 opener 插件', error)
        }
        const { openUrl } = await import('@tauri-apps/plugin-opener')
        await openUrl(url)
        return null
    }
    return window.open(url, windowName)
}
