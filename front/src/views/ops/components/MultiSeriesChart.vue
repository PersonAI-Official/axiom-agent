<script lang="ts">
/** 图例与图表共用的序列配色（按序列下标取模） */
export const CHART_PALETTE = [
    '#4f8ef7', '#22c55e', '#f59e0b', '#ef4444', '#a855f7',
    '#06b6d4', '#ec4899', '#84cc16', '#f97316', '#14b8a6',
]
</script>

<script setup lang="ts">
import { computed, ref } from 'vue'

/**
 * 多序列折线图（Grafana 式单图叠加）：所有序列共享 X（时间）/Y（值）轴，
 * 图例点击切换显隐，hover 十字线显示各序列在该时刻的取值。自绘 SVG，无图表库依赖。
 */
export interface ChartSeries {
    name: string
    points: Array<[number, number]>
}

const props = withDefaults(
    defineProps<{
        series: ChartSeries[]
        height?: number
        hiddenIds?: number[]
    }>(),
    { height: 280, hiddenIds: () => [] },
)

const emit = defineEmits<{ toggle: [idx: number] }>()

const WIDTH = 1000
const PAD_L = 60
const PAD_R = 14
const PAD_T = 12
const PAD_B = 24

const PALETTE = CHART_PALETTE

const hidden = computed(() => new Set(props.hiddenIds))
const hover = ref<{ x: number; ts: number } | null>(null)

const innerW = WIDTH - PAD_L - PAD_R
const innerH = computed(() => props.height - PAD_T - PAD_B)

const visible = computed(() => props.series.map((s, i) => ({ ...s, idx: i })).filter((s) => !hidden.value.has(s.idx)))

const bounds = computed(() => {
    let tsMin = Infinity
    let tsMax = -Infinity
    let vMin = Infinity
    let vMax = -Infinity
    for (const s of visible.value) {
        for (const [ts, v] of s.points) {
            if (ts < tsMin) tsMin = ts
            if (ts > tsMax) tsMax = ts
            if (v < vMin) vMin = v
            if (v > vMax) vMax = v
        }
    }
    if (!Number.isFinite(tsMin)) return null
    if (vMax === vMin) { vMax += 1; vMin -= 1 }
    return { tsMin, tsMax, vMin, vMax }
})

function xOf(ts: number): number {
    const b = bounds.value
    if (!b || b.tsMax === b.tsMin) return PAD_L
    return PAD_L + ((ts - b.tsMin) / (b.tsMax - b.tsMin)) * innerW
}

function yOf(v: number): number {
    const b = bounds.value
    if (!b) return PAD_T
    return PAD_T + (1 - (v - b.vMin) / (b.vMax - b.vMin)) * innerH.value
}

const paths = computed(() =>
    visible.value.map((s, i) => ({
        idx: s.idx,
        name: s.name,
        color: PALETTE[s.idx % PALETTE.length],
        d: s.points
            .map(([ts, v], j) => `${j === 0 ? 'M' : 'L'}${xOf(ts).toFixed(1)},${yOf(v).toFixed(1)}`)
            .join(' '),
    })),
)

const yTicks = computed(() => {
    const b = bounds.value
    if (!b) return []
    return [0, 0.25, 0.5, 0.75, 1].map((f) => {
        const v = b.vMin + (b.vMax - b.vMin) * (1 - f)
        return { y: PAD_T + f * innerH.value, label: fmtValue(v) }
    })
})

const xTicks = computed(() => {
    const b = bounds.value
    if (!b) return []
    return [0, 0.5, 1].map((f) => {
        const ts = b.tsMin + (b.tsMax - b.tsMin) * f
        return { x: PAD_L + f * innerW, label: fmtTime(ts) }
    })
})

function fmtValue(v: number): string {
    const abs = Math.abs(v)
    if (abs >= 1e9) return `${(v / 1e9).toFixed(1)}G`
    if (abs >= 1e6) return `${(v / 1e6).toFixed(1)}M`
    if (abs >= 1e3) return `${(v / 1e3).toFixed(1)}k`
    if (abs >= 1) return String(Math.round(v * 100) / 100)
    return String(Math.round(v * 10000) / 10000)
}

function fmtTime(ts: number): string {
    const d = new Date(ts)
    const p = (n: number) => String(n).padStart(2, '0')
    return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`
}

/** hover：最近采样时刻上各可见序列的取值 */
const hoverValues = computed(() => {
    if (!hover.value || !bounds.value) return null
    const ts = hover.value.ts
    const rows = visible.value.map((s) => {
        let best = s.points[0]
        for (const p of s.points) {
            if (Math.abs(p[0] - ts) < Math.abs(best[0] - ts)) best = p
        }
        return { name: s.name, color: PALETTE[s.idx % PALETTE.length], value: best ? fmtValue(best[1]) : '—' }
    })
    return { x: hover.value.x, ts, rows: rows.slice(0, 8) }
})

function onMove(e: MouseEvent) {
    const svg = e.currentTarget as SVGSVGElement
    const rect = svg.getBoundingClientRect()
    const px = ((e.clientX - rect.left) / rect.width) * WIDTH
    if (px < PAD_L || px > WIDTH - PAD_R || !bounds.value) {
        hover.value = null
        return
    }
    const b = bounds.value
    const ts = b.tsMin + ((px - PAD_L) / innerW) * (b.tsMax - b.tsMin)
    hover.value = { x: px, ts }
}
</script>

<template>
  <div class="msc" :style="{ height: `${height}px` }">
    <svg
      :viewBox="`0 0 ${WIDTH} ${height}`"
      preserveAspectRatio="none"
      class="msc-svg"
      @mousemove="onMove"
      @mouseleave="hover = null"
    >
      <line
        v-for="t in yTicks"
        :key="`y${t.y}`"
        :x1="PAD_L" :x2="WIDTH - PAD_R" :y1="t.y" :y2="t.y"
        class="msc-grid"
      />
      <text v-for="t in yTicks" :key="`yl${t.y}`" :x="PAD_L - 6" :y="t.y + 3" class="msc-axis" text-anchor="end">{{ t.label }}</text>
      <text v-for="t in xTicks" :key="`xl${t.x}`" :x="t.x" :y="height - 6" class="msc-axis" :text-anchor="t.x < PAD_L + innerW / 2 ? 'start' : t.x > WIDTH - PAD_R - innerW / 2 ? 'end' : 'middle'">{{ t.label }}</text>
      <path v-for="p in paths" :key="p.idx" :d="p.d" fill="none" :stroke="p.color" stroke-width="1.6" vector-effect="non-scaling-stroke" />
      <line
        v-if="hover"
        :x1="hover.x" :x2="hover.x" :y1="PAD_T" :y2="height - PAD_B"
        class="msc-cross"
      />
    </svg>
    <div
      v-if="hoverValues && hoverValues.rows.length"
      class="msc-tip"
      :style="hoverValues.x > WIDTH * 0.6 ? { right: '8px' } : { left: `${(hoverValues.x / WIDTH) * 100}%` }"
    >
      <div class="msc-tip-time">{{ fmtTime(hoverValues.ts) }}</div>
      <div v-for="r in hoverValues.rows" :key="r.name" class="msc-tip-row">
        <span class="msc-tip-dot" :style="{ background: r.color }"></span>
        <span class="msc-tip-name" :title="r.name">{{ r.name }}</span>
        <span class="msc-tip-value">{{ r.value }}</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.msc { position: relative; width: 100%; }
.msc-svg { width: 100%; height: 100%; display: block; }
.msc-grid { stroke: rgba(127, 127, 127, 0.18); stroke-width: 1; vector-effect: non-scaling-stroke; }
.msc-axis { fill: var(--app-text-tertiary, #888); font-size: 10px; }
.msc-cross { stroke: rgba(127, 127, 127, 0.5); stroke-width: 1; vector-effect: non-scaling-stroke; }
.msc-tip {
  position: absolute;
  top: 8px;
  background: var(--app-bg, rgba(20, 20, 28, 0.95));
  border: 1px solid var(--app-line-dark, rgba(127, 127, 127, 0.3));
  border-radius: 4px;
  padding: 6px 8px;
  font-size: 11px;
  pointer-events: none;
  max-width: 320px;
  z-index: 2;
}
.msc-tip-time { color: var(--app-text-tertiary); margin-bottom: 4px; }
.msc-tip-row { display: flex; align-items: center; gap: 6px; line-height: 1.5; }
.msc-tip-dot { flex: 0 0 8px; width: 8px; height: 8px; border-radius: 2px; }
.msc-tip-name { color: var(--app-text-secondary); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 200px; }
.msc-tip-value { margin-left: auto; color: var(--app-text); font-variant-numeric: tabular-nums; }
</style>
