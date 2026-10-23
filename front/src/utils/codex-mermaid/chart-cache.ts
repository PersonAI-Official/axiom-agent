/**
 * 图表渲染结果缓存（模块级）：同一段源码 + 明暗 + 配色 + 宿主 token 只布局一次。
 *
 * 必须放在独立模块中而不是 `MermaidBlock.vue` 的 `<script setup>`：后者里的顶层
 * 变量会被编译进每个组件实例的 `setup()`，滚动虚拟化/消息重渲染时命中不了。
 */

export interface CachedChart {
    svg: string
    width: number
    height: number
    surface: string
}

/** 缓存上限：单张 SVG 数十 KB，40 条约几 MB，兼顾内存与命中率。 */
const CACHE_LIMIT = 40

const chartCache = new Map<string, CachedChart>()

/** 读取缓存并维持近似 LRU（命中后移到队尾）。 */
export function readChartCache(key: string): CachedChart | null {
    const entry = chartCache.get(key)
    if (!entry) return null
    chartCache.delete(key)
    chartCache.set(key, entry)
    return entry
}

/** 写入缓存并按上限淘汰最久未使用的条目。 */
export function writeChartCache(key: string, entry: CachedChart) {
    chartCache.delete(key)
    chartCache.set(key, entry)
    while (chartCache.size > CACHE_LIMIT) {
        const oldest = chartCache.keys().next().value
        if (oldest === undefined) break
        chartCache.delete(oldest)
    }
}

export function clearChartCache() {
    chartCache.clear()
}

export function getChartCacheSize(): number {
    return chartCache.size
}