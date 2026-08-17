// 图谱节点视觉工具：lucide 图标 → SVG data URI、根节点判定、BFS 层级、力导向布局
import { h, render } from 'vue'

// ---------- lucide 图标 → SVG data URI ----------

const iconUriCache = new Map<string, string>()

/**
 * 将 lucide 图标组件渲染为带指定描边颜色的 SVG data URI（供 G6 画布 Image 使用）。
 * lucide 图标以 `color` prop 直接写入 SVG `stroke` 属性，无需手抄 path，任意 lucide 图标可用。
 */
export function lucideIconDataUri(icon: any, color: string, size = 15): string {
    const key = `${size}:${color}:${icon?.name ?? icon?.__name ?? 'icon'}`
    const cached = iconUriCache.get(key)
    if (cached) return cached

    const host = document.createElement('div')
    host.style.position = 'fixed'
    host.style.left = '-9999px'
    host.style.top = '-9999px'
    document.body.appendChild(host)
    try {
        const vnode = h(icon, { size, color, 'stroke-width': 1.75 })
        render(vnode, host)
        const svg = host.querySelector('svg')
        const html = svg ? svg.outerHTML : ''
        const uri = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(html)}`
        iconUriCache.set(key, uri)
        return uri
    } finally {
        render(null, host)
        document.body.removeChild(host)
    }
}

// ---------- 根节点判定 ----------

/** 优先固定根节点 id "0"（长期记忆），否则取无入边的节点，再否则取第一个节点 */
export function resolveRootId(
    nodes: { id: string }[],
    edges: { source: string; target: string }[],
): string {
    if (!nodes.length) return ''
    if (nodes.some((n) => n.id === '0')) return '0'
    const hasIncoming = new Set(edges.map((e) => e.target))
    const noIncoming = nodes.filter((n) => !hasIncoming.has(n.id))
    if (noIncoming.length) return noIncoming[0].id
    return nodes[0].id
}

// ---------- BFS 层级 ----------

/** 从根节点 BFS 计算每个节点的层级（未连通的节点归 0） */
export function computeLevels(
    nodes: { id: string }[],
    edges: { source: string; target: string }[],
    rootId: string,
): Map<string, number> {
    const levels = new Map<string, number>()
    if (!rootId) {
        for (const n of nodes) levels.set(n.id, 0)
        return levels
    }
    const adjacency = new Map<string, string[]>()
    for (const n of nodes) adjacency.set(n.id, [])
    for (const e of edges) {
        if (!adjacency.has(e.source) || !adjacency.has(e.target)) continue
        adjacency.get(e.source)!.push(e.target)
        adjacency.get(e.target)!.push(e.source)
    }
    const queue: string[] = [rootId]
    levels.set(rootId, 0)
    let head = 0
    while (head < queue.length) {
        const current = queue[head++]
        const level = levels.get(current) ?? 0
        for (const neighbor of adjacency.get(current) ?? []) {
            if (levels.has(neighbor)) continue
            levels.set(neighbor, level + 1)
            queue.push(neighbor)
        }
    }
    for (const n of nodes) if (!levels.has(n.id)) levels.set(n.id, 0)
    return levels
}

// ---------- 力导向布局（力导向基线，同参考项目 person-ai-rust） ----------

/** 超过该节点数时关闭力模拟动画（布局一次算完，保证大图流畅） */
export const FORCE_ANIMATION_NODE_LIMIT = 1000

/** 节点直径（与旧版样式一致，全为 40px 圆） */
export const KG_NODE_SIZE = 40

export function buildForceLayout(width: number, height: number, nodeCount: number): any {
    return {
        type: 'd3-force',
        animation: nodeCount <= FORCE_ANIMATION_NODE_LIMIT,
        centerX: width / 2,
        centerY: height / 2,
        alphaDecay: 0.055,
        velocityDecay: 0.24,
        nodeSize: () => KG_NODE_SIZE,
        nodeSpacing: 40,
        link: {
            distance: (_edge: any, source: any) =>
                Number(source?.data?.level ?? 0) <= 0 ? 160 : 100,
            strength: (_edge: any, source: any) =>
                Number(source?.data?.level ?? 0) === 1 ? 0.6 : 0.12,
        },
        manyBody: {
            // 叶子节点（度数小）斥力更强，向外扩散，避免挤成一团
            strength: (node: any) => (Number(node?.data?.degree ?? 0) <= 1 ? -520 : -260),
        },
        collide: {
            radius: () => KG_NODE_SIZE / 2 + 18,
            strength: 0.85,
            iterations: 2,
        },
        center: { strength: 0.06 },
    }
}
