<script setup lang="ts">
import { computed } from 'vue'
import { parseMetricTime } from '@/views/ops/stores/servers'

/**
 * 极简折线趋势图（SVG，无外部图表依赖）
 *
 * 只画「一条指标 + 阈值线」：中间件详情页的主趋势图要求一眼看出越线时刻，
 * 多选题图/多指标叠加会把结论埋掉，故不做多序列。
 */
const props = withDefaults(
    defineProps<{
        points: Array<{ ts: string; value: number }>
        unit?: string
        precision?: number
        color?: string
        height?: number
        /** 阈值线（warning < critical，越高越坏的指标按上沿画） */
        warning?: number | null
        critical?: number | null
        /** 为空时展示空态文案 */
        emptyText?: string
        /** 时间轴粒度：≤24h 显示时分，更长区间显示月日（库内时间为 UTC，展示转本地） */
        range?: string
    }>(),
    {
        unit: '',
        precision: 1,
        color: 'var(--app-accent)',
        height: 180,
        warning: null,
        critical: null,
        emptyText: '暂无采样数据',
        range: '1h',
    }
)

const VW = 640

const values = computed(() => props.points.map((p) => p.value))
const hasData = computed(() => values.value.length > 0)
/** 1 个点画不出趋势（只能画一条水平线），少于 2 个点直接给「待累积」提示 */
const hasEnough = computed(() => values.value.length >= 2)

/** 纵轴范围：贴合数据并容纳阈值线，避免阈值线跑到画布外 */
const bounds = computed(() => {
    const list = [...values.value]
    if (props.warning != null) list.push(props.warning)
    if (props.critical != null) list.push(props.critical)
    if (!list.length) return { min: 0, max: 1 }
    let min = Math.min(...list)
    let max = Math.max(...list)
    if (min === max) {
        // 只有一个采样点、或全部采样值相同：按量级给一段可视区间，
        // 否则面积路径会从 0 一直填到画布底，看起来像一块蓝色色块。
        const spread = Math.max(Math.abs(max) * 0.2, 0.5)
        min -= spread
        max += spread
    }
    const pad = (max - min) * 0.12
    return { min: min - pad, max: max + pad }
})

function xAt(index: number): number {
    const n = values.value.length
    if (n <= 1) return VW / 2
    return (index / (n - 1)) * VW
}

function yAt(value: number): number {
    const { min, max } = bounds.value
    const ratio = (value - min) / (max - min || 1)
    return (1 - ratio) * (props.height - 8) + 4
}

const linePath = computed(() => {
    if (!hasData.value) return ''
    return (
        'M' +
        props.points
            .map((p, i) => `${xAt(i).toFixed(1)},${yAt(p.value).toFixed(1)}`)
            .join(' L')
    )
})

/** 数据是平的（全部相等）时面积会变成一整块色块，只保留线 */
const flatSeries = computed(() => {
    const list = values.value
    return list.length > 0 && Math.max(...list) === Math.min(...list)
})

const areaPath = computed(() => {
    if (!linePath.value || flatSeries.value) return ''
    return `${linePath.value} L${VW},${props.height} L0,${props.height} Z`
})

const gid = 'trend-' + Math.random().toString(36).slice(2, 8)

const gridLines = computed(() => {
    const { min, max } = bounds.value
    return [0.25, 0.5, 0.75].map((ratio) => {
        const value = min + (max - min) * ratio
        return { y: yAt(value), label: format(value) }
    })
})

function format(value: number, digits = props.precision): string {
    if (!Number.isFinite(value)) return '—'
    if (Math.abs(value) >= 10000) return `${(value / 1000).toFixed(1)}k`
    return value.toFixed(digits)
}

const lastValue = computed(() =>
    hasData.value ? values.value[values.value.length - 1] : null
)
const extremes = computed(() => {
    if (!hasData.value) return { min: 0, max: 0, avg: 0 }
    const list = values.value
    const sum = list.reduce((acc, v) => acc + v, 0)
    return {
        min: Math.min(...list),
        max: Math.max(...list),
        avg: sum / list.length,
    }
})
/** 库内 create_time 是 UTC（CURRENT_TIMESTAMP 口径），轴标签按本地时间展示 */
function fmtTs(ts: string): string {
    if (!ts) return ''
    const date = new Date(parseMetricTime(ts))
    const pad = (n: number) => String(n).padStart(2, '0')
    const day = `${pad(date.getMonth() + 1)}-${pad(date.getDate())}`
    const time = `${pad(date.getHours())}:${pad(date.getMinutes())}`
    return ['7d', '30d'].includes(props.range) ? day : time
}
const firstTs = computed(() => fmtTs(props.points[0]?.ts ?? ''))
const lastTs = computed(() => fmtTs(props.points[props.points.length - 1]?.ts ?? ''))
</script>

<template>
  <div class="trend-chart">
    <div v-if="!hasData" class="empty ops-mono-tag">{{ emptyText }}</div>
    <template v-else-if="!hasEnough">
      <div class="chart-head">
        <span class="last ops-mono">
          {{ format(lastValue ?? 0) }}<span class="unit">{{ unit }}</span>
        </span>
      </div>
      <div class="empty">采样点不足（当前 {{ values.length }} 个），累积 2 个以上采样后展示趋势</div>
    </template>
    <template v-else>
      <div class="chart-head">
        <span class="last ops-mono">
          {{ format(lastValue ?? 0) }}<span class="unit">{{ unit }}</span>
        </span>
        <span class="stats ops-mono-tag">
          最小 {{ format(extremes.min) }}{{ unit }} · 平均 {{ format(extremes.avg) }}{{ unit }} ·
          最大 {{ format(extremes.max) }}{{ unit }}
        </span>
      </div>
      <svg
        class="canvas"
        :viewBox="`0 0 ${VW} ${height}`"
        preserveAspectRatio="none"
        :style="{ height: height + 'px' }"
      >
        <defs>
          <linearGradient :id="gid" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" :stop-color="color" stop-opacity="0.28" />
            <stop offset="100%" :stop-color="color" stop-opacity="0" />
          </linearGradient>
        </defs>
        <line
          v-for="g in gridLines"
          :key="g.label + g.y"
          x1="0"
          :y1="g.y"
          :x2="VW"
          :y2="g.y"
          class="grid"
        />
        <line
          v-if="warning != null"
          x1="0"
          :y1="yAt(warning)"
          :x2="VW"
          :y2="yAt(warning)"
          class="threshold threshold--warn"
        />
        <line
          v-if="critical != null"
          x1="0"
          :y1="yAt(critical)"
          :x2="VW"
          :y2="yAt(critical)"
          class="threshold threshold--critical"
        />
        <path :d="areaPath" :fill="`url(#${gid})`" />
        <path :d="linePath" fill="none" :stroke="color" stroke-width="1.6" />
      </svg>
      <div class="chart-foot ops-mono-tag">
        <span>{{ firstTs }}</span>
        <span class="legend">
          <i class="ops-dot" :style="{ background: color }" />
          <span v-if="warning != null">warning {{ warning }}{{ unit }}</span>
          <span v-if="critical != null" class="critical">critical {{ critical }}{{ unit }}</span>
        </span>
        <span>{{ lastTs }}</span>
      </div>
    </template>
  </div>
</template>

<style scoped lang="scss">
.trend-chart {
  width: 100%;
}

.empty {
  padding: 24px 0;
  text-align: center;
  color: var(--app-text-tertiary);
}

.chart-head {
  display: flex;
  align-items: baseline;
  gap: 12px;
  margin-bottom: 4px;
}

.last {
  font-size: 22px;
  font-weight: 600;
  color: var(--app-text);
  .unit {
    margin-left: 2px;
    font-size: 12px;
    font-weight: 500;
    color: var(--app-text-tertiary);
  }
}

.stats {
  color: var(--app-text-tertiary);
  font-size: 11px;
}

.canvas {
  display: block;
  width: 100%;
}

.grid {
  stroke: var(--app-line-dark);
  stroke-width: 0.5;
  stroke-dasharray: 2 4;
}

.threshold {
  stroke-width: 0.8;
  stroke-dasharray: 4 3;
  &--warn {
    stroke: var(--app-warning);
  }
  &--critical {
    stroke: var(--app-danger);
  }
}

.chart-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 11px;
  color: var(--app-text-tertiary);
  margin-top: 2px;
  .legend {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    .critical {
      color: var(--app-danger);
    }
  }
}
</style>