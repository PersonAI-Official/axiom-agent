import { ref, computed, type ComputedRef } from 'vue'

// ---------- 力导向仿真 ----------
interface SimNode {
    id: string
    x: number
    y: number
    vx: number
    vy: number
    pinned: boolean
}

interface Interaction {
    type: 'node' | 'pan'
    moved: boolean
    downX: number
    downY: number
    id?: string
    offX?: number
    offY?: number
    origPanX?: number
    origPanY?: number
}

const REPULSION = 6000
const SPRING_LEN = 110
const SPRING_K = 0.03
const CENTER_K = 0.012
const DAMPING = 0.86
const VMAX = 30

export function useForceLayout(options: {
    graph: ComputedRef<{ nodes: { id: string }[]; edges: { source: string; target: string }[] }>
    adjacency: ComputedRef<Map<string, string[]>>
}) {
    const { graph, adjacency } = options

    const canvasRef = ref<HTMLElement>()
    const width = ref(900)
    const height = ref(620)
    const panX = ref(0)
    const panY = ref(0)
    const zoom = ref(1)
    const selectedId = ref<string | null>(null)

    const simNodes = ref<SimNode[]>([])
    const simMap = computed(() => new Map<string, SimNode>(simNodes.value.map((n) => [n.id, n])))

    function initLayout() {
        const cx = width.value / 2
        const cy = height.value / 2
        const r = Math.min(width.value, height.value) * 0.3
        const nodes = graph.value.nodes
        simNodes.value = nodes.map((nd, i) => {
            const angle = (i / nodes.length) * Math.PI * 2
            return {
                id: nd.id,
                x: cx + Math.cos(angle) * r + (Math.random() - 0.5) * 30,
                y: cy + Math.sin(angle) * r + (Math.random() - 0.5) * 30,
                vx: 0,
                vy: 0,
                pinned: false,
            }
        })
        panX.value = 0
        panY.value = 0
        zoom.value = 1
        restTicks = 0
    }

    // 仿真主循环：库仑斥力 + 弹簧引力 + 向心引力 + 阻尼
    function step(): boolean {
        const nodes = simNodes.value
        const n = nodes.length
        if (!n) return false
        const cx = width.value / 2
        const cy = height.value / 2
        const map = simMap.value
        let moved = false
        for (let i = 0; i < n; i++) {
            const a = nodes[i]
            let fx = 0
            let fy = 0
            // 节点间斥力
            for (let j = 0; j < n; j++) {
                if (i === j) continue
                const b = nodes[j]
                let dx = a.x - b.x
                let dy = a.y - b.y
                let dist2 = dx * dx + dy * dy
                if (dist2 < 1) {
                    dx = (i - j) * 0.5
                    dy = (Math.random() - 0.5)
                    dist2 = dx * dx + dy * dy || 1
                }
                const dist = Math.sqrt(dist2)
                const f = REPULSION / dist2
                fx += (dx / dist) * f
                fy += (dy / dist) * f
            }
            // 边的弹簧力
            const neighbors = adjacency.value.get(a.id)
            if (neighbors) {
                for (const otherId of neighbors) {
                    const b = map.get(otherId)
                    if (!b) continue
                    const dx = b.x - a.x
                    const dy = b.y - a.y
                    const dist = Math.sqrt(dx * dx + dy * dy) || 0.01
                    const f = (dist - SPRING_LEN) * SPRING_K
                    fx += (dx / dist) * f
                    fy += (dy / dist) * f
                }
            }
            // 向心引力
            fx += (cx - a.x) * CENTER_K
            fy += (cy - a.y) * CENTER_K

            if (a.pinned) continue
            a.vx = (a.vx + fx) * DAMPING
            a.vy = (a.vy + fy) * DAMPING
            const sp = Math.hypot(a.vx, a.vy)
            if (sp > VMAX) {
                a.vx = (a.vx / sp) * VMAX
                a.vy = (a.vy / sp) * VMAX
            }
            const nx = a.x + a.vx
            const ny = a.y + a.vy
            if (Math.abs(nx - a.x) > 0.05 || Math.abs(ny - a.y) > 0.05) {
                a.x = nx
                a.y = ny
                moved = true
            }
        }
        return moved
    }

    let rafId = 0
    let restTicks = 0

    function tick() {
        const moved = step()
        if (moved) {
            restTicks = 0
        } else {
            restTicks++
            if (restTicks > 40) {
                rafId = 0
                return
            }
        }
        rafId = requestAnimationFrame(tick)
    }

    function ensureRunning() {
        if (rafId) return
        restTicks = 0
        rafId = requestAnimationFrame(tick)
    }

    function stopSim() {
        if (rafId) cancelAnimationFrame(rafId)
        rafId = 0
    }

    // ---------- 交互：拖拽节点 / 平移 / 缩放 ----------
    let interaction: Interaction | null = null

    function toSim(clientX: number, clientY: number) {
        const rect = canvasRef.value!.getBoundingClientRect()
        const sx = clientX - rect.left
        const sy = clientY - rect.top
        return { x: (sx - panX.value) / zoom.value, y: (sy - panY.value) / zoom.value }
    }

    function onWindowPointerMove(e: PointerEvent) {
        if (!interaction) return
        if (interaction.type === 'node' && interaction.id != null) {
            const node = simMap.value.get(interaction.id)
            if (node) {
                const { x, y } = toSim(e.clientX, e.clientY)
                node.x = x + (interaction.offX ?? 0)
                node.y = y + (interaction.offY ?? 0)
            }
        } else if (interaction.type === 'pan') {
            panX.value = (interaction.origPanX ?? 0) + (e.clientX - interaction.downX)
            panY.value = (interaction.origPanY ?? 0) + (e.clientY - interaction.downY)
        }
        if (!interaction.moved && Math.hypot(e.clientX - interaction.downX, e.clientY - interaction.downY) > 4) {
            interaction.moved = true
        }
    }

    function onWindowPointerUp() {
        if (interaction) {
            if (interaction.type === 'node' && !interaction.moved && interaction.id) {
                selectedId.value = interaction.id
            } else if (interaction.type === 'pan' && !interaction.moved) {
                selectedId.value = null
            }
        }
        interaction = null
        window.removeEventListener('pointermove', onWindowPointerMove)
        window.removeEventListener('pointerup', onWindowPointerUp)
    }

    function onNodePointerDown(e: PointerEvent, id: string) {
        e.stopPropagation()
        e.preventDefault()
        const node = simMap.value.get(id)
        if (!node) return
        const { x, y } = toSim(e.clientX, e.clientY)
        node.pinned = true
        interaction = {
            type: 'node',
            moved: false,
            downX: e.clientX,
            downY: e.clientY,
            id,
            offX: node.x - x,
            offY: node.y - y,
        }
        ensureRunning()
        window.addEventListener('pointermove', onWindowPointerMove)
        window.addEventListener('pointerup', onWindowPointerUp)
    }

    function onBgPointerDown(e: PointerEvent) {
        interaction = {
            type: 'pan',
            moved: false,
            downX: e.clientX,
            downY: e.clientY,
            origPanX: panX.value,
            origPanY: panY.value,
        }
        window.addEventListener('pointermove', onWindowPointerMove)
        window.addEventListener('pointerup', onWindowPointerUp)
    }

    function onWheel(e: WheelEvent) {
        const rect = canvasRef.value!.getBoundingClientRect()
        const sx = e.clientX - rect.left
        const sy = e.clientY - rect.top
        const factor = Math.exp(-e.deltaY * 0.0015)
        const newZoom = Math.min(2.5, Math.max(0.4, zoom.value * factor))
        const simX = (sx - panX.value) / zoom.value
        const simY = (sy - panY.value) / zoom.value
        panX.value = sx - simX * newZoom
        panY.value = sy - simY * newZoom
        zoom.value = newZoom
    }

    function resetLayout() {
        selectedId.value = null
        initLayout()
        ensureRunning()
    }

    // ---------- 画布尺寸 / 生命周期 ----------
    let ro: ResizeObserver | null = null

    function setupCanvas() {
        const el = canvasRef.value
        if (!el) return
        width.value = el.clientWidth || 900
        height.value = el.clientHeight || 620
        if (graph.value.nodes.length) initLayout()
        ensureRunning()
        ro = new ResizeObserver(() => {
            const e = canvasRef.value
            if (!e) return
            const w = e.clientWidth
            const h = e.clientHeight
            if (w) width.value = w
            if (h) height.value = h
        })
        ro.observe(el)
    }

    function teardownCanvas() {
        stopSim()
        if (ro) {
            ro.disconnect()
            ro = null
        }
        interaction = null
        window.removeEventListener('pointermove', onWindowPointerMove)
        window.removeEventListener('pointerup', onWindowPointerUp)
    }

    // ---------- 派生渲染数据 ----------
    const viewTransform = computed(
        () => `translate(${panX.value} ${panY.value}) scale(${zoom.value})`,
    )
    const layerStyle = computed(() => ({
        transform: `translate(${panX.value}px, ${panY.value}px) scale(${zoom.value})`,
        transformOrigin: '0 0',
    }))

    const edgeList = computed(() =>
        graph.value.edges.map((e, i) => {
            const s = simMap.value.get(e.source)
            const t = simMap.value.get(e.target)
            const active = !!selectedId.value && (e.source === selectedId.value || e.target === selectedId.value)
            return {
                i,
                x1: s?.x ?? 0,
                y1: s?.y ?? 0,
                x2: t?.x ?? 0,
                y2: t?.y ?? 0,
                active,
            }
        }),
    )

    const highlightIds = computed(() => {
        const id = selectedId.value
        if (!id) return new Set<string>()
        const s = new Set<string>([id])
        const neighbors = adjacency.value.get(id)
        if (neighbors) neighbors.forEach((nb) => s.add(nb))
        return s
    })

    return {
        canvasRef,
        width,
        height,
        panX,
        panY,
        zoom,
        selectedId,
        simNodes,
        simMap,
        initLayout,
        resetLayout,
        ensureRunning,
        onNodePointerDown,
        onBgPointerDown,
        onWheel,
        setupCanvas,
        teardownCanvas,
        viewTransform,
        layerStyle,
        edgeList,
        highlightIds,
    }
}