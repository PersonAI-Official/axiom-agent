import elkLayouts from '@mermaid-js/layout-elk'
import type { LayoutLoaderDefinition } from 'mermaid'

export const LAYOUT_NAME = 'codex-flowchart'

type MermaidApi = typeof import('mermaid')['default']

/**
 * 等同客户端内置的 `chatgpt-flowchart` 布局包装器：
 * 复用 `@mermaid-js/layout-elk` 的 `elk.layered`，在外层补齐客户端的节点
 * 几何、连线端点收缩与箭头标记修正。
 */
export function createCodexLayout(): LayoutLoaderDefinition {
    const elk = elkLayouts.find((layout) => layout.name === 'elk')
    if (!elk) throw new Error('The installed ELK package has no elk layout.')
    return {
        ...elk,
        name: LAYOUT_NAME,
        loader: async () => {
            const renderer = await elk.loader()
            return {
                async render(data: any, svg: any, helpers: any, ...rest: any[]) {
                    for (const node of data.nodes) {
                        if (node.isGroup) continue
                        if (['diamond', 'diam', 'decision', 'question'].includes(node.shape)) {
                            node.shape = 'rect'
                            node.cssClasses = `${node.cssClasses ?? ''} mermaid-decision`
                        }
                        if (
                            [
                                'rect',
                                'squareRect',
                                'proc',
                                'process',
                                'rectangle',
                                'rounded',
                                'roundedRect',
                                'event'
                            ].includes(node.shape)
                        ) {
                            node.shape = 'rect'
                            node.padding = 16
                            node.labelPaddingX = 36
                            node.height = Math.max(node.height ?? 0, 60)
                        }
                    }
                    await renderer.render(
                        data,
                        svg,
                        {
                            ...helpers,
                            insertEdge(parent: any, edge: any, ...args: any[]) {
                                const points = edge.points ?? []
                                const adjusted = points.map((point: any) => ({ ...point }))
                                for (const [endpoint, neighbor, type] of [
                                    [0, 1, edge.arrowTypeStart],
                                    [points.length - 1, points.length - 2, edge.arrowTypeEnd]
                                ] as const) {
                                    const point = points[endpoint]
                                    const next = points[neighbor]
                                    if (type !== 'arrow_point' || !point || !next) continue
                                    const dx = next.x - point.x
                                    const dy = next.y - point.y
                                    const length = Math.hypot(dx, dy)
                                    if (length === 0) continue
                                    const gap = Math.min(8, Math.max(0, length / 2 - 4))
                                    adjusted[endpoint] = {
                                        x: point.x + (dx / length) * gap,
                                        y: point.y + (dy / length) * gap
                                    }
                                }
                                return helpers.insertEdge(parent, { ...edge, points: adjusted }, ...args)
                            },
                            async insertEdgeLabel(parent: any, edge: any) {
                                const group = await helpers.insertEdgeLabel(parent, edge)
                                const rect = group.querySelector('rect.background')
                                const text = group.querySelector('text')
                                if (edge.label && rect && text) {
                                    const box = text.getBBox()
                                    const height = Math.max(26, box.height + 8)
                                    rect.setAttribute('x', String(box.x - 12))
                                    rect.setAttribute('y', String(box.y - (height - box.height) / 2))
                                    rect.setAttribute('width', String(box.width + 24))
                                    rect.setAttribute('height', String(height))
                                    rect.style.removeProperty('stroke')
                                    const full = group.getBBox()
                                    edge.width = full.width
                                    edge.height = full.height
                                    group.parentElement?.setAttribute(
                                        'transform',
                                        `translate(${-full.x - full.width / 2},${-full.y - full.height / 2})`
                                    )
                                }
                                return group
                            }
                        },
                        ...rest
                    )

                    // 上游 ELK 适配包克隆子图节点时把 domId 变成 "[object Object]"，
                    // 集群 g.id 会变成非法值且同页重复：这里统一改成合法唯一 id（仅影响 DOM 标识）。
                    svg.selectAll('g.cluster').each(function (this: any) {
                        const element = this as Element
                        const current = element.getAttribute('id') ?? ''
                        if (current && !current.includes('[object')) return
                        element.setAttribute(
                            'id',
                            `codex-cluster-${Date.now().toString(36)}-${Math.random()
                                .toString(36)
                                .slice(2, 8)}`
                        )
                    })

                    // 客户端箭头：开放式箭翼，端点沿线向内缩进（最多 8）。
                    const diagonal = 4.5 / Math.SQRT2
                    const inset = 4 - diagonal
                    svg
                        .selectAll(
                            'marker[id$="-pointEnd"], marker[id*="-pointEnd_"], marker[id$="-pointStart"], marker[id*="-pointStart_"]'
                        )
                        .attr('viewBox', '-5 -5 10 10')
                        .attr('markerWidth', 10)
                        .attr('markerHeight', 10)
                        .attr('refX', 0)
                        .attr('refY', 0)
                        .selectAll('path')
                        .style('fill', 'none')
                        .style('stroke-width', '1')
                        .style('stroke-dasharray', 'none')
                        .style('stroke-linecap', 'round')
                        .style('stroke-linejoin', 'round')
                    svg
                        .selectAll('marker[id$="-pointEnd"] path, marker[id*="-pointEnd_"] path')
                        .attr(
                            'd',
                            `M 0 0 L 4 0 M ${inset} ${-diagonal} L 4 0 L ${inset} ${diagonal}`
                        )
                    svg
                        .selectAll('marker[id$="-pointStart"] path, marker[id*="-pointStart_"] path')
                        .attr(
                            'd',
                            `M 0 0 L -4 0 M ${-inset} ${-diagonal} L -4 0 L ${-inset} ${diagonal}`
                        )
                }
            }
        }
    }
}

/**
 * 布局测量与页面 CSS 隔离：临时把 SVG 放进 shadow root，避免应用样式干扰
 * 标签换行/尺寸测量；结束时再把 SVG 移回原位。临时标记副本保留 marker 查找。
 */
export function isolateLayout(layout: LayoutLoaderDefinition): LayoutLoaderDefinition {
    return {
        ...layout,
        loader: async () => {
            const renderer = await layout.loader()
            return {
                async render(data: any, selection: any, helpers: any, ...rest: any[]) {
                    const svg = selection.node()
                    if (!svg?.parentElement) throw new Error('Missing Mermaid render container.')
                    const host = svg.ownerDocument.createElement('div')
                    svg.parentElement.append(host)
                    const shadow = host.attachShadow({ mode: 'open' })
                    shadow.append(svg)
                    try {
                        await renderer.render(
                            data,
                            selection.selectAll(function (this: any) {
                                return [this]
                            }),
                            {
                                ...helpers,
                                insertMarkers(...args: any[]) {
                                    helpers.insertMarkers(...args)
                                    for (const marker of svg.querySelectorAll('marker')) {
                                        host.append(marker.cloneNode(true))
                                    }
                                },
                                insertEdge(...args: any[]) {
                                    const result = helpers.insertEdge(...args)
                                    for (const marker of host.querySelectorAll('marker')) {
                                        if (!shadow.getElementById(marker.id)) {
                                            svg.append(marker.cloneNode(true))
                                        }
                                    }
                                    return result
                                }
                            },
                            ...rest
                        )
                    } finally {
                        host.before(svg)
                        host.remove()
                    }
                }
            }
        }
    }
}

let registered = false

/** 注册 `codex-flowchart`（以及 ELK 自带布局）。Mermaid 全局配置共享，重复调用只生效一次。 */
export function registerCodexLayout(mermaid: MermaidApi) {
    if (registered) return
    mermaid.registerLayoutLoaders([...elkLayouts, createCodexLayout()].map(isolateLayout))
    registered = true
}