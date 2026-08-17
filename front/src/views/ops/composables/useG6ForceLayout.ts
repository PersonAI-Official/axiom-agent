// G6 力导向图谱画布：替换原自绘 useForceLayout。
// 仅替换渲染层：数据仍来自 opsKg store，节点/连线外观与旧版保持一致（圆形+圆内图标+圆外标签+现有配色）。
import { ref, watch, onBeforeUnmount, type ComputedRef } from 'vue'
import { CanvasEvent, Graph, GraphEvent, NodeEvent } from '@antv/g6'
import type { KGEdge, KGNode } from '../types'
import {
    FORCE_ANIMATION_NODE_LIMIT,
    KG_NODE_SIZE,
    buildForceLayout,
    computeLevels,
    lucideIconDataUri,
    resolveRootId,
} from './kgNodeVisual'

/** 节点视觉映射结果（由调用方按类型提供，与旧版 vis() 保持一致） */
export interface KgNodeVisual {
    color: string
    bg: string
    border: string
    icon: any
}

type G6Data = any

export function useG6ForceLayout(options: {
    graph: ComputedRef<{ nodes: KGNode[]; edges: KGEdge[] }>
    resolveVisual: (type: string) => KgNodeVisual
}) {
    const { graph, resolveVisual } = options

    const canvasRef = ref<HTMLElement>()
    const selectedId = ref<string | null>(null)

    let g: Graph | null = null
    let ro: ResizeObserver | null = null
    let renderToken = 0
    let pendingViewport: 'fit' | 'center' | null = null

    // CSS 变量 → 具体颜色（Canvas 无法直接使用 CSS 变量）
    const themeColors = { lineDark: '#e5e5e7', accent: '#007aff', text: '#1d1d1f', white: '#ffffff' }
    function resolveThemeColors() {
        if (typeof document === 'undefined') return
        const cs = getComputedStyle(document.documentElement)
        const pick = (name: string, fallback: string) => cs.getPropertyValue(name).trim() || fallback
        themeColors.lineDark = pick('--app-line-dark', themeColors.lineDark)
        themeColors.accent = pick('--app-accent', themeColors.accent)
        themeColors.text = pick('--app-text', themeColors.text)
        themeColors.white = pick('--app-white', themeColors.white)
    }
    resolveThemeColors()

    // 将含 CSS 变量的颜色字符串解析为具体颜色（Canvas 无法使用 CSS 变量）
    function resolveCssColor(value: string): string {
        if (!value || !value.includes('var(') || typeof document === 'undefined') return value
        const cs = getComputedStyle(document.documentElement)
        return value.replace(/var\((--[a-zA-Z0-9-]+)\)/g, (_m, name: string) => {
            return cs.getPropertyValue(name).trim() || name
        })
    }

    function viewportSize() {
        const el = canvasRef.value
        return { width: el?.clientWidth || 900, height: el?.clientHeight || 620 }
    }

    function edgeIdOf(e: KGEdge): string {
        return e.id ?? `${e.source}->${e.target}`
    }

    // ---------- 数据映射：KG 数据 → G6 数据（样式照旧） ----------
    function buildG6Data(): G6Data {
        const { nodes, edges } = graph.value
        const rootId = resolveRootId(nodes, edges)
        const levels = computeLevels(nodes, edges, rootId)
        const degree = new Map<string, number>()
        for (const e of edges) {
            degree.set(e.source, (degree.get(e.source) ?? 0) + 1)
            degree.set(e.target, (degree.get(e.target) ?? 0) + 1)
        }

        const nodeIds = new Set(nodes.map((n) => n.id))
        return {
            nodes: nodes.map((n) => {
                const v = resolveVisual(n.type)
                const bg = resolveCssColor(v.bg)
                const border = resolveCssColor(v.border)
                const iconColor = resolveCssColor(v.color)
                return {
                    id: n.id,
                    data: {
                        label: n.label,
                        type: n.type,
                        level: levels.get(n.id) ?? 0,
                        degree: degree.get(n.id) ?? 0,
                    },
                    style: {
                        size: KG_NODE_SIZE,
                        fill: bg,
                        stroke: border,
                        lineWidth: 1,
                        // 基础显式定义 opacity：G6 清除 dim 状态时才能把透明度还原为 1
                        //（否则状态合并会沿用上次 dim 留下的 0.32，导致整图变灰）
                        opacity: 1,
                        iconSrc: lucideIconDataUri(v.icon, iconColor, 15),
                        iconWidth: 15,
                        iconHeight: 15,
                        labelText: n.label,
                        labelFill: themeColors.text,
                        labelFontSize: 12,
                        labelPlacement: 'bottom',
                        labelOffsetY: KG_NODE_SIZE / 2 + 5,
                        labelBackground: true,
                        labelBackgroundFill: themeColors.white,
                        labelBackgroundStroke: themeColors.lineDark,
                        labelBackgroundRadius: 4,
                        labelPadding: [1, 6],
                        cursor: 'grab',
                    },
                }
            }),
            edges: edges
                .filter((e) => nodeIds.has(e.source) && nodeIds.has(e.target))
                .map((e) => ({
                    id: edgeIdOf(e),
                    source: e.source,
                    target: e.target,
                    style: { stroke: themeColors.lineDark, lineWidth: 1 },
                })),
        }
    }

    // ---------- 状态同步：选中高亮 + 其余变暗（复刻旧版 --dim / --active） ----------
    function syncStates() {
        if (!g) return
        const id = selectedId.value
        const relatedNodes = new Set<string>()
        const relatedEdges = new Set<string>()
        if (id) {
            relatedNodes.add(id)
            for (const e of graph.value.edges) {
                if (e.source === id || e.target === id) {
                    relatedEdges.add(edgeIdOf(e))
                    relatedNodes.add(e.source)
                    relatedNodes.add(e.target)
                }
            }
        }
        for (const n of graph.value.nodes) {
            if (!id) g.setElementState(n.id, [])
            else if (n.id === id) g.setElementState(n.id, ['selected', 'highlight'])
            else if (relatedNodes.has(n.id)) g.setElementState(n.id, ['highlight'])
            else g.setElementState(n.id, ['dim'])
        }
        for (const e of graph.value.edges) {
            const eid = edgeIdOf(e)
            if (!id || !relatedEdges.has(eid)) g.setElementState(eid, [])
            else g.setElementState(eid, ['highlight'])
        }
    }

    function setSelected(nodeId: string | null) {
        selectedId.value = nodeId
    }

    // TEMP-VERIFY
    ;(window as any).__kgSetSelected = setSelected
    ;(window as any).__kgGetGraph = () => g

    // selectedId 可能被外部（GraphPage 详情面板）直接赋值，统一在这里同步高亮/变暗状态
    watch(selectedId, () => syncStates())

    // ---------- 图创建 / 渲染 ----------
    function bindEvents() {
        if (!g) return
        g.on(NodeEvent.CLICK, (event: any) => {
            const id = event?.target?.id ? String(event.target.id) : ''
            if (id) setSelected(id)
        })
        g.on(CanvasEvent.CLICK, () => setSelected(null))
        g.on(GraphEvent.AFTER_LAYOUT, () => {
            const mode = pendingViewport
            pendingViewport = null
            if (mode === 'fit') void g?.fitView()
            else if (mode === 'center') void g?.fitCenter()
        })
    }

    // 小图：力模拟持续运行，用 drag-element-force（拖拽有物理交互）；
    // 大图：布局一次算完，力模拟已停止，只能用普通 drag-element。
    function resolveBehaviors(nodeCount: number) {
        return [
            'drag-canvas',
            'zoom-canvas',
            nodeCount <= FORCE_ANIMATION_NODE_LIMIT ? 'drag-element-force' : 'drag-element',
        ]
    }

    function buildOptions(width: number, height: number, data: G6Data) {
        return {
            container: canvasRef.value,
            width,
            height,
            padding: [40, 40, 90, 40],
            animation: { duration: 360, easing: 'ease-in-out' },
            zoomRange: [0.25, 3.5] as [number, number],
            data,
            node: {
                type: 'circle',
                state: {
                    highlight: { lineWidth: 1.6 },
                    selected: { lineWidth: 2.5, stroke: themeColors.accent },
                    dim: { opacity: 0.32 },
                },
            },
            edge: {
                type: 'line',
                state: {
                    highlight: { stroke: themeColors.accent, lineWidth: 1.6 },
                },
            },
            layout: buildForceLayout(width, height, data.nodes.length),
            behaviors: resolveBehaviors(data.nodes.length),
        }
    }

    async function syncGraphData(mode: 'fit' | 'center' = 'center') {
        if (!g) return
        const token = ++renderToken
        pendingViewport = mode
        const data = buildG6Data()
        const { width, height } = viewportSize()
        g.setLayout(buildForceLayout(width, height, data.nodes.length))
        g.setBehaviors(resolveBehaviors(data.nodes.length))
        g.setData(data)
        await g.render()
        if (token !== renderToken) return
        syncStates()
    }

    function setupCanvas() {
        const el = canvasRef.value
        if (!el || g) return
        resolveThemeColors()
        const { width, height } = viewportSize()
        g = new Graph(buildOptions(width, height, { nodes: [], edges: [] }))
        bindEvents()
        if (graph.value.nodes.length) void syncGraphData('fit')
        ro = new ResizeObserver(() => {
            const e = canvasRef.value
            if (!e || !g) return
            const w = e.clientWidth
            const h = e.clientHeight
            if (w && h) g.setSize(w, h)
        })
        ro.observe(el)
    }

    async function resetLayout() {
        if (!g) return
        setSelected(null)
        pendingViewport = 'fit'
        const data = buildG6Data()
        const { width, height } = viewportSize()
        g.setLayout(buildForceLayout(width, height, data.nodes.length))
        g.setBehaviors(resolveBehaviors(data.nodes.length))
        g.setData(data)
        await g.render()
    }

    function teardownCanvas() {
        if (ro) {
            ro.disconnect()
            ro = null
        }
        if (g) {
            g.destroy()
            g = null
        }
        renderToken++
        pendingViewport = null
        selectedId.value = null
    }

    // 图谱数据变化（搜索/重新加载）时重新渲染布局
    watch(
        () => graph.value.nodes,
        (nodes) => {
            if (g && nodes.length) void syncGraphData('center')
        },
    )

    onBeforeUnmount(() => {
        teardownCanvas()
    })

    return {
        canvasRef,
        selectedId,
        setupCanvas,
        teardownCanvas,
        resetLayout,
    }
}
