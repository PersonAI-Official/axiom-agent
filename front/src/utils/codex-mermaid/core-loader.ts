/**
 * Mermaid 核心模块的模块级单例加载器。
 *
 * `MermaidBlock.vue` 会在 `onMounted` 时调用 `loadMermaidCore()`，多个图表组件实例
 * 共享同一个 Promise，避免重复走动态 import。与图表缓存同理，状态必须放在独立模块，
 * 否则会退化成每个组件实例各自加载一份。
 */

export interface HostTheme {
    dark: boolean
    palette: any
    tokens: Record<string, any>
}

export interface MermaidCore {
    renderCodexMermaid: (source: string, options: Record<string, any>) => Promise<string>
    readHostTheme: (root: HTMLElement | null, dark: boolean) => HostTheme
    subscribeHostTheme?: (listener: () => void) => () => void
}

let corePromise: Promise<MermaidCore> | null = null
let loadedCore: MermaidCore | null = null

/** 已就绪的核心模块；未加载完成时返回 null，用于渲染前的同步缓存命中判断。 */
export function getLoadedMermaidCore(): MermaidCore | null {
    return loadedCore
}

/** 首次需要渲染时才加载 mermaid + ELK（不要把重量级依赖静态打进入口）。 */
export function loadMermaidCore(): Promise<MermaidCore> {
    if (!corePromise) {
        corePromise = Promise.all([
            import('@/utils/codex-mermaid'),
            import('@/utils/codex-mermaid/host-theme')
        ])
            .then(([renderer, host]) => {
                const core: MermaidCore = {
                    renderCodexMermaid: renderer.renderCodexMermaid,
                    readHostTheme: host.readHostTheme,
                    subscribeHostTheme: host.subscribeHostTheme
                }
                loadedCore = core
                return core
            })
            .catch((error) => {
                corePromise = null
                throw error
            })
    }
    return corePromise
}