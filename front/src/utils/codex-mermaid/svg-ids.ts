/**
 * 图表缓存复用同一个 SVG 字符串时，同一页面会出现重复的 `id`（marker、滤镜、
 * 渐变都按根 id 派生）。插入 DOM 前给已存在的 id 换一个唯一后缀，避免引用串到
 * 另一张图上。源码中生成的 id 本身是随机值，正常首次插入不会触发改写。
 *
 * 注意 Vue 的 `v-html` 要到下一轮 patch 才真正插入 DOM：同一 tick 连续挂载两张
 * 同源图时 `document.getElementById()` 都取不到，因此这里额外维护「已预留」
 * 集合。调用方在 patch 完成后必须调用 `releaseSvgId()`（另加超时兜底），这样
 * 顺序挂载（先卸载再挂载）仍能复用同一 id，而同一 tick 的并行挂载会被改写。
 */

let idSeed = 0
const reservedIds = new Set<string>()

const extractSvgId = (svg: string): string | null => {
    const match = svg.match(/<svg[^>]*\sid="([^"]+)"/i)
    return match ? match[1] : null
}

const reserveId = (id: string) => {
    reservedIds.add(id)
    // 兜底：调用方忘记释放（组件提前卸载）时也不要永久占位。
    if (typeof window !== 'undefined') {
        window.setTimeout(() => reservedIds.delete(id), 2000)
    }
    // 极端情况下 Set 也不应无限增长。
    while (reservedIds.size > 256) {
        const oldest = reservedIds.values().next().value
        if (oldest === undefined) break
        reservedIds.delete(oldest)
    }
}

/** 组件把 SVG 写进 DOM 后调用，释放预留（此后判断改走 document.getElementById）。 */
export function releaseSvgId(svg: string) {
    const id = extractSvgId(svg)
    if (id) reservedIds.delete(id)
}

export function withUniqueSvgId(svg: string): string {
    const current = extractSvgId(svg)
    if (!current) return svg
    const inDocument = typeof document !== 'undefined' && document.getElementById(current)
    if (!inDocument && !reservedIds.has(current)) {
        reserveId(current)
        return svg
    }
    const next = `${current}-i${(idSeed += 1).toString(36)}`
    reserveId(next)
    return svg.split(current).join(next)
}