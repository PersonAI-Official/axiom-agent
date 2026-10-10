<script setup lang="ts">
import { ref, computed, watch, onMounted } from 'vue'
import { CalendarClock } from 'lucide-vue-next'

// Cron 表达式选择组件：用「频率 + 时间」下拉代替手写 cron，降低操作难度。
// 生成标准 5 字段表达式（分 时 日 月 周）；无法识别的表达式回退为「自定义」原始输入。
const props = defineProps<{ modelValue: string }>()
const emit = defineEmits<{ 'update:modelValue': [string] }>()

type Freq = 'interval-min' | 'hourly' | 'interval-hour' | 'daily' | 'weekly' | 'monthly' | 'custom'

const freq = ref<Freq>('daily')
const intervalMin = ref(30)
const minute = ref(0)
const intervalHour = ref(2)
const hour = ref(9)
const weekday = ref(1)
const monthDay = ref(1)
const customExpr = ref('')

const freqOptions: { value: Freq; label: string }[] = [
    { value: 'interval-min', label: '每隔几分钟' },
    { value: 'hourly', label: '每小时' },
    { value: 'interval-hour', label: '每隔几小时' },
    { value: 'daily', label: '每天' },
    { value: 'weekly', label: '每周' },
    { value: 'monthly', label: '每月' },
    { value: 'custom', label: '自定义表达式' },
]

// 最小触发间隔 30 分钟（后端强制校验，更快会被拒绝），不提供更低频的分钟选项
const intervalMinOptions = [30]
const intervalHourOptions = [2, 3, 4, 6, 8, 12]
const minuteOptions = Array.from({ length: 60 }, (_, i) => i)
const hourOptions = Array.from({ length: 24 }, (_, i) => i)
const weekdayOptions = [
    { value: 1, label: '周一' },
    { value: 2, label: '周二' },
    { value: 3, label: '周三' },
    { value: 4, label: '周四' },
    { value: 5, label: '周五' },
    { value: 6, label: '周六' },
    { value: 0, label: '周日' },
]
const monthDayOptions = Array.from({ length: 31 }, (_, i) => i + 1)

// 由当前选择生成 cron 表达式
const cron = computed(() => {
    switch (freq.value) {
    case 'interval-min':
        return `*/${intervalMin.value} * * * *`
    case 'hourly':
        return `${minute.value} * * * *`
    case 'interval-hour':
        return `${minute.value} */${intervalHour.value} * * *`
    case 'daily':
        return `${minute.value} ${hour.value} * * *`
    case 'weekly':
        return `${minute.value} ${hour.value} * * ${weekday.value}`
    case 'monthly':
        return `${minute.value} ${hour.value} ${monthDay.value} * *`
    default:
        return customExpr.value.trim()
    }
})

const pad = (n: number) => String(n).padStart(2, '0')
const weekdayLabel = (w: number) => weekdayOptions.find((o) => o.value === w)?.label ?? ''

// 人类可读的周期描述
const humanText = computed(() => {
    switch (freq.value) {
    case 'interval-min':
        return `每 ${intervalMin.value} 分钟执行一次`
    case 'hourly':
        return `每小时的第 ${minute.value} 分钟执行`
    case 'interval-hour':
        return `每 ${intervalHour.value} 小时的第 ${minute.value} 分钟执行`
    case 'daily':
        return `每天 ${pad(hour.value)}:${pad(minute.value)} 执行`
    case 'weekly':
        return `每${weekdayLabel(weekday.value)} ${pad(hour.value)}:${pad(minute.value)} 执行`
    case 'monthly':
        return `每月 ${monthDay.value} 日 ${pad(hour.value)}:${pad(minute.value)} 执行`
    default:
        return cron.value ? '使用自定义 Cron 表达式' : '请输入 Cron 表达式'
    }
})

// 选择变化时同步给父组件
watch(cron, (v) => emit('update:modelValue', v))

// 解析外部传入的表达式（如模版预填），识别为已知模式，否则回退自定义
function applyExternal(expr: string) {
    const parts = expr.trim().split(/\s+/)
    if (parts.length !== 5) {
        freq.value = 'custom'
        customExpr.value = expr
        return
    }
    const [m, h, dom, mon, dow] = parts
    const num = (s: string) => (/^\d+$/.test(s) ? Number(s) : NaN)
    let match: RegExpExecArray | null

    match = /^\*\/(\d+)$/.exec(m)
    if (match && h === '*' && dom === '*' && mon === '*' && dow === '*') {
        // 低于 30 分钟的高频表达式不做结构化回显，回退自定义输入由用户调整
        if (Number(match[1]) >= 30) {
            intervalMin.value = Number(match[1])
            freq.value = 'interval-min'
            return
        }
    }
    match = /^\*\/(\d+)$/.exec(h)
    if (!isNaN(num(m)) && match && dom === '*' && mon === '*' && dow === '*') {
        minute.value = num(m)
        intervalHour.value = Number(match[1])
        freq.value = 'interval-hour'
        return
    }
    if (!isNaN(num(m)) && h === '*' && dom === '*' && mon === '*' && dow === '*') {
        minute.value = num(m)
        freq.value = 'hourly'
        return
    }
    if (!isNaN(num(m)) && !isNaN(num(h)) && dom === '*' && mon === '*' && dow === '*') {
        minute.value = num(m)
        hour.value = num(h)
        freq.value = 'daily'
        return
    }
    if (!isNaN(num(m)) && !isNaN(num(h)) && dom === '*' && mon === '*' && !isNaN(num(dow))) {
        minute.value = num(m)
        hour.value = num(h)
        weekday.value = num(dow) % 7
        freq.value = 'weekly'
        return
    }
    if (!isNaN(num(m)) && !isNaN(num(h)) && !isNaN(num(dom)) && mon === '*' && dow === '*') {
        minute.value = num(m)
        hour.value = num(h)
        monthDay.value = num(dom)
        freq.value = 'monthly'
        return
    }
    freq.value = 'custom'
    customExpr.value = expr
}

watch(
    () => props.modelValue,
    (v) => {
        if (v && v !== cron.value) applyExternal(v)
    },
    { immediate: true },
)

onMounted(() => {
    // 父组件未给初始值时，把当前默认选择同步出去，保证表单可提交
    if (!props.modelValue && cron.value) emit('update:modelValue', cron.value)
})
</script>

<template>
  <div class="cron-picker">
    <div class="cron-row">
      <select v-model="freq" class="ops-input ops-mono cron-select cron-select--freq">
        <option v-for="o in freqOptions" :key="o.value" :value="o.value">{{ o.label }}</option>
      </select>

      <template v-if="freq === 'interval-min'">
        <span class="cron-text">每</span>
        <select v-model="intervalMin" class="ops-input ops-mono cron-select">
          <option v-for="n in intervalMinOptions" :key="n" :value="n">{{ n }}</option>
        </select>
        <span class="cron-text">分钟</span>
      </template>

      <template v-else-if="freq === 'hourly'">
        <span class="cron-text">第</span>
        <select v-model="minute" class="ops-input ops-mono cron-select">
          <option v-for="n in minuteOptions" :key="n" :value="n">{{ pad(n) }}</option>
        </select>
        <span class="cron-text">分</span>
      </template>

      <template v-else-if="freq === 'interval-hour'">
        <span class="cron-text">每</span>
        <select v-model="intervalHour" class="ops-input ops-mono cron-select">
          <option v-for="n in intervalHourOptions" :key="n" :value="n">{{ n }}</option>
        </select>
        <span class="cron-text">小时，第</span>
        <select v-model="minute" class="ops-input ops-mono cron-select">
          <option v-for="n in minuteOptions" :key="n" :value="n">{{ pad(n) }}</option>
        </select>
        <span class="cron-text">分</span>
      </template>

      <template v-else-if="freq === 'daily'">
        <select v-model="hour" class="ops-input ops-mono cron-select">
          <option v-for="n in hourOptions" :key="n" :value="n">{{ pad(n) }} 时</option>
        </select>
        <select v-model="minute" class="ops-input ops-mono cron-select">
          <option v-for="n in minuteOptions" :key="n" :value="n">{{ pad(n) }} 分</option>
        </select>
      </template>

      <template v-else-if="freq === 'weekly'">
        <select v-model="weekday" class="ops-input ops-mono cron-select">
          <option v-for="o in weekdayOptions" :key="o.value" :value="o.value">{{ o.label }}</option>
        </select>
        <select v-model="hour" class="ops-input ops-mono cron-select">
          <option v-for="n in hourOptions" :key="n" :value="n">{{ pad(n) }} 时</option>
        </select>
        <select v-model="minute" class="ops-input ops-mono cron-select">
          <option v-for="n in minuteOptions" :key="n" :value="n">{{ pad(n) }} 分</option>
        </select>
      </template>

      <template v-else-if="freq === 'monthly'">
        <select v-model="monthDay" class="ops-input ops-mono cron-select">
          <option v-for="n in monthDayOptions" :key="n" :value="n">{{ n }} 日</option>
        </select>
        <select v-model="hour" class="ops-input ops-mono cron-select">
          <option v-for="n in hourOptions" :key="n" :value="n">{{ pad(n) }} 时</option>
        </select>
        <select v-model="minute" class="ops-input ops-mono cron-select">
          <option v-for="n in minuteOptions" :key="n" :value="n">{{ pad(n) }} 分</option>
        </select>
      </template>

      <input
        v-else
        v-model="customExpr"
        class="ops-input ops-mono cron-custom-input"
        placeholder="分 时 日 月 周，如 0 3 * * *"
      />
    </div>

    <div class="cron-preview">
      <CalendarClock :size="12" class="ops-tone-accent" />
      <code v-if="cron" class="ops-mono cron-code">{{ cron }}</code>
      <span class="cron-human">{{ humanText }}</span>
      <span class="cron-hint">最快每 30 分钟执行一次</span>
    </div>
  </div>
</template>

<style scoped lang="scss">
.cron-picker {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.cron-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}

.cron-select {
  height: 32px;
  padding: 0 8px;
  font-size: 13px;
  width: auto;
  cursor: pointer;
}

.cron-select--freq {
  min-width: 120px;
}

.cron-text {
  font-size: 12px;
  color: var(--app-text-secondary);
  white-space: nowrap;
}

.cron-custom-input {
  flex: 1;
  min-width: 200px;
  height: 32px;
  padding: 0 10px;
  font-size: 13px;
}

.cron-preview {
  display: flex;
  align-items: center;
  gap: 8px;
  border-radius: var(--app-radius-xs);
  border: 1px dashed var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 6px 10px;
}

.cron-code {
  font-size: 12px;
  color: var(--app-accent);
}

.cron-human {
  font-size: 12px;
  color: var(--app-text-secondary);
}

.cron-hint {
  margin-left: auto;
  font-size: 11px;
  color: var(--app-text-secondary);
  white-space: nowrap;
}
</style>
