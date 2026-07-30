<script setup lang="ts">
import { computed } from 'vue'

const props = withDefaults(
    defineProps<{
    data: number[]
    color?: string
    height?: number
    fill?: boolean
  }>(),
    { color: 'var(--app-accent)', height: 36, fill: true }
)

const width = 120
const path = computed(() => {
    const d = props.data
    if (!d.length) return ''
    const max = Math.max(...d, 1)
    const min = Math.min(...d, 0)
    const range = max - min || 1
    const step = width / (d.length - 1 || 1)
    const pts = d.map((v, i) => {
        const x = i * step
        const y = props.height - ((v - min) / range) * (props.height - 4) - 2
        return `${x.toFixed(1)},${y.toFixed(1)}`
    })
    return 'M' + pts.join(' L')
})

const areaPath = computed(() => {
    if (!path.value) return ''
    return path.value + ` L${width},${props.height} L0,${props.height} Z`
})

const gid = 'sg-' + Math.random().toString(36).slice(2, 7)
</script>

<template>
  <svg :viewBox="`0 0 ${width} ${height}`" preserveAspectRatio="none" class="sparkline" :style="{ height: height + 'px' }">
    <defs>
      <linearGradient :id="gid" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0%" :stop-color="color" stop-opacity="0.35" />
        <stop offset="100%" :stop-color="color" stop-opacity="0" />
      </linearGradient>
    </defs>
    <path v-if="fill" :d="areaPath" :fill="`url(#${gid})`" />
    <path :d="path" fill="none" :stroke="color" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
  </svg>
</template>

<style scoped>
.sparkline {
  width: 100%;
  display: block;
}
</style>
