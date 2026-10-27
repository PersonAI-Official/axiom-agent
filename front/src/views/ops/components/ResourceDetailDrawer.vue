<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import {
    Activity,
    AlertTriangle,
    ArrowLeftRight,
    BookOpen,
    ChevronDown,
    Link2,
    Pencil,
    Play,
    RefreshCw,
    Trash2,
} from 'lucide-vue-next'
import Drawer from './Drawer.vue'
import MetricTrendChart from './MetricTrendChart.vue'
import { parseMetricTime } from '../stores/servers'
import resourceApi, {
    type ResourceDetail,
    type ResourceListItem,
    type ResourceRule,
    type ResourceTrend,
    type ResourceTrendRange,
} from '@/api/moudels/resource'

/**
 * 资源详情抽屉（无 tab）
 *
 * 首屏信息顺序固定：一句话结论 → 4 个核心信号 → 未恢复告警 → 主趋势图。
 * 其余信息（全部指标 / 规则 / 依赖 / 采集日志 / 处置手册）一律折叠，
 * 避免用户一进来就被指标表格淹没。
 */
const props = defineProps<{
    open: boolean
    resourceId: string | null
    /** 依赖关系编辑的可选目标（页面已有全量清单，避免再查一次） */
    allResources: ResourceListItem[]
}>()

const emit = defineEmits<{
    close: []
    edit: [item: ResourceListItem]
    deleted: [id: string]
    missing: []
    select: [id: string]
}>()

const detail = ref<ResourceDetail | null>(null)
const loading = ref(false)
const errorText = ref('')
const actionMsg = ref('')
const range = ref<ResourceTrendRange>('1h')
const trend = ref<ResourceTrend | null>(null)
const trendLoading = ref(false)
const activeMetric = ref('')
const expanded = ref<Record<string, boolean>>({})
const ruleDrafts = ref<Record<string, { warning: number | null; critical: number | null; forSecs: number; enabled: boolean }>>({})
const savingRuleId = ref('')
const depTarget = ref('')
const depBusy = ref(false)

async function load() {
    const id = props.resourceId
    if (!id) {
        detail.value = null
        return
    }
    loading.value = true
    errorText.value = ''
    actionMsg.value = ''
    try {
        detail.value = await resourceApi.get(id)
        const pinnedMetric = detail.value.resource.diagnosticKey || detail.value.latest[0]?.key || ''
        activeMetric.value = pinnedMetric
        ruleDrafts.value = Object.fromEntries(
            detail.value.rules.map((rule) => [
                rule.id,
                {
                    warning: rule.warning ?? null,
                    critical: rule.critical ?? null,
                    forSecs: rule.forSecs,
                    enabled: rule.enabled,
                },
            ])
        )
        await loadTrend()
    } catch (e) {
        const message = String((e as Error)?.message ?? e)
        detail.value = null
        if (message.includes('资源不存在')) {
            // 常见于旧链接 / 服务器详情跳转后资源已被删除：提示并让父组件收起抽屉
            errorText.value = '该资源不存在或已被删除'
            emit('missing')
        } else {
            errorText.value = message
        }
    } finally {
        loading.value = false
    }
}

async function loadTrend() {
    const id = props.resourceId
    if (!id || !activeMetric.value) {
        trend.value = null
        return
    }
    trendLoading.value = true
    try {
        trend.value = await resourceApi.metricTrend(id, activeMetric.value, range.value)
    } catch {
        trend.value = null
    } finally {
        trendLoading.value = false
    }
}

watch(() => [props.open, props.resourceId], () => {
    if (props.open && props.resourceId) load()
}, { immediate: true })

watch(range, () => loadTrend())
watch(activeMetric, () => loadTrend())

const profile = computed(() => detail.value?.profile ?? null)

const metricDef = computed(() => {
    const key = activeMetric.value
    return profile.value?.metrics.find((m) => m.key === key) ?? null
})

/** 核心信号卡：pinned 指标（每类型 ≤4）+ 采集口径 */
const signals = computed(() => {
    const d = detail.value
    if (!d) return []
    const latestMap = new Map(d.latest.map((m) => [m.key, m]))
    return d.profile.metrics
        .filter((m) => m.pinned)
        .map((def) => {
            const value = latestMap.get(def.key)
            return {
                key: def.key,
                label: def.label,
                unit: def.unit,
                precision: def.precision,
                value: value?.value ?? null,
                text: value?.text ?? null,
                tone: toneOf(
                    def.key,
                    value?.value ?? null,
                    def.warning ?? null,
                    def.critical ?? null,
                    def.higherIsWorse ?? true,
                ),
            }
        })
})

function toneOf(
    key: string,
    value: number | null,
    warning: number | null,
    critical: number | null,
    higherWorseDefault: boolean,
): string {
    if (value == null || !detail.value) return 'faint'
    const rule = detail.value.rules.find((r) => r.metricKey === key)
    const warn = rule?.warning ?? warning
    const crit = rule?.critical ?? critical
    // 没有自定义规则时按指标定义的方向判定（命中率这类「越小越差」不能默认越大越差）
    const higherWorse = rule?.op ? rule.op === 'gte' : higherWorseDefault
    if (crit != null) {
        if (higherWorse ? value >= crit : value <= crit) return 'danger'
    }
    if (warn != null) {
        if (higherWorse ? value >= warn : value <= warn) return 'warn'
    }
    return 'ok'
}

function fmt(value: number | null, precision = 1): string {
    if (value == null || !Number.isFinite(value)) return '—'
    return value.toFixed(precision)
}

/** 库内时间列是 UTC，展示统一转本地；空值给占位符 */
function fmtTime(value?: string | null): string {
    if (!value) return '无记录'
    const date = new Date(parseMetricTime(value))
    if (Number.isNaN(date.getTime())) return value
    const pad = (n: number) => String(n).padStart(2, '0')
    return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`
}

/** 部署方式展示名（库里存 code，页面不直接露出 k8s / docker 这类小写 code） */
function installTypeLabel(value: string): string {
    const labels: Record<string, string> = {
        direct: '直接部署',
        docker: 'Docker',
        podman: 'Podman',
        k8s: 'K8s',
    }
    return labels[value] ?? value
}

function shortText(value: string, limit: number): string {
    return value.length > limit ? `${value.slice(0, limit)}…` : value
}

/** 一句话结论：状态 + 最严重问题，避免用户自己拼判断 */
const conclusion = computed(() => {
    const d = detail.value
    if (!d) return null
    const item = d.resource
    const label = `${item.typeLabel}「${item.name}」`
    if (!item.enabled) return { tone: 'faint', text: `${label} 已停用，不参与采集与告警。` }
    if (item.status === 'offline') {
        return {
            tone: 'danger',
            text: `${label} 采集失败：${item.statusText || '连续探测失败，资源不可达'}。最近一次成功采集：${fmtTime(item.lastCollectAt)}。`,
        }
    }
    if (d.alerts.length) {
        const worst = d.alerts[0]
        const metric = worst.metricKey
            ? profile.value?.metrics.find((m) => m.key === worst.metricKey)?.label ?? worst.metricKey
            : ''
        return {
            tone: worst.level === 'critical' ? 'danger' : 'warn',
            text: `${label} 有 ${d.alerts.length} 条告警未恢复：${metric}${metric ? ' ' : ''}${worst.message}`,
        }
    }
    if (item.status === 'warning') {
        return { tone: 'warn', text: `${label} 指标已越过预警线，但服务仍可访问，建议关注趋势。` }
    }
    if (item.status === 'unknown') {
        return {
            tone: 'faint',
            text: `${label} 还没有采集结果：${item.dataPlane === 'probe' ? '当前为「探活 + SSH 辅助」，只能判断端口可达性（有承载主机时补磁盘/监听）。' : '等待下一轮采集，或点击「立即检测」。'}`,
        }
    }
    return { tone: 'ok', text: `${label} 运行正常，最近采集：${fmtTime(item.lastCollectAt)}。` }
})

async function runTest() {
    if (!props.resourceId || !detail.value) return
    actionMsg.value = '正在检测…'
    try {
        const result = await resourceApi.test(props.resourceId)
        actionMsg.value = result.ok
            ? `检测成功：${result.samples.map((s) => `${s.label} ${fmt(s.value)}${s.unit}`).join(' · ')}`
            : `检测失败：${result.statusText}`
        await load()
    } catch (e) {
        actionMsg.value = `检测失败：${String((e as Error)?.message ?? e)}`
    }
}

async function toggleEnabled() {
    const d = detail.value
    if (!d) return
    try {
        await resourceApi.setEnabled(d.resource.id, !d.resource.enabled)
        await load()
    } catch (e) {
        actionMsg.value = String((e as Error)?.message ?? e)
    }
}

async function removeResource() {
    const d = detail.value
    if (!d) return
    if (!window.confirm(`确认删除资源「${d.resource.name}」？其指标、规则、采集日志与告警将一并清理。`)) return
    try {
        await resourceApi.remove(d.resource.id)
        emit('deleted', d.resource.id)
        emit('close')
    } catch (e) {
        actionMsg.value = String((e as Error)?.message ?? e)
    }
}

async function saveRule(rule: ResourceRule) {
    const draft = ruleDrafts.value[rule.id]
    if (!draft) return
    savingRuleId.value = rule.id
    try {
        await resourceApi.ruleUpdate({
            ruleId: rule.id,
            warning: draft.warning,
            critical: draft.critical,
            forSecs: draft.forSecs,
            enabled: draft.enabled,
        })
        await load()
        actionMsg.value = '规则已保存'
    } catch (e) {
        actionMsg.value = String((e as Error)?.message ?? e)
    } finally {
        savingRuleId.value = ''
    }
}

async function resetRules() {
    if (!props.resourceId) return
    try {
        await resourceApi.ruleReset(props.resourceId)
        await load()
        actionMsg.value = '已重置为类型建议阈值'
    } catch (e) {
        actionMsg.value = String((e as Error)?.message ?? e)
    }
}

async function addDependency() {
    if (!props.resourceId || !depTarget.value) return
    depBusy.value = true
    try {
        await resourceApi.dependencyAdd(props.resourceId, depTarget.value)
        depTarget.value = ''
        await load()
        actionMsg.value = '依赖关系已新增'
    } catch (e) {
        actionMsg.value = String((e as Error)?.message ?? e)
    } finally {
        depBusy.value = false
    }
}

async function removeDependency(targetId: string, direction: 'up' | 'down') {
    if (!props.resourceId) return
    depBusy.value = true
    try {
        if (direction === 'down') {
            await resourceApi.dependencyRemove(props.resourceId, targetId)
        } else {
            await resourceApi.dependencyRemove(targetId, props.resourceId)
        }
        await load()
        actionMsg.value = '依赖关系已删除'
    } catch (e) {
        actionMsg.value = String((e as Error)?.message ?? e)
    } finally {
        depBusy.value = false
    }
}

const dependencyCandidates = computed(() =>
    props.allResources.filter(
        (item) =>
            item.id !== props.resourceId &&
            item.kind !== 'app' &&
            !detail.value?.downstream.some((n) => n.id === item.id)
    )
)

const summaryToneClass = (tone: string) => `tone--${tone}`

function toggle(key: string) {
    expanded.value[key] = !expanded.value[key]
}

const rangeOptions: Array<{ key: ResourceTrendRange; label: string }> = [
    { key: '1h', label: '1 小时' },
    { key: '6h', label: '6 小时' },
    { key: '24h', label: '24 小时' },
    { key: '7d', label: '7 天' },
    { key: '30d', label: '30 天' },
]

const alertLevelLabel: Record<string, string> = {
    critical: '严重',
    warning: '警告',
    info: '提示',
}
</script>

<template>
  <Drawer :open="open" :title="detail ? `${detail.resource.typeLabel} · ${detail.resource.name}` : '资源详情'" width="720px" @close="emit('close')">
    <div v-if="loading && !detail" class="state ops-mono-tag">加载中…</div>
    <div v-else-if="errorText" class="state err ops-mono-tag">{{ errorText }}</div>
    <div v-else-if="detail" class="detail">
      <!-- 一句话结论 -->
      <div v-if="conclusion" class="conclusion" :class="summaryToneClass(conclusion.tone)">
        <span class="ops-dot" :class="`ops-dot--${conclusion.tone === 'ok' ? 'ok' : conclusion.tone === 'warn' ? 'warn' : conclusion.tone === 'danger' ? 'danger' : 'faint'}`" />
        <span>{{ conclusion.text }}</span>
      </div>

      <div class="meta-row ops-mono">
        <span class="badge">{{ detail.resource.dataPlaneLabel }}</span>
        <span class="badge">{{ detail.resource.address || '未填地址' }}</span>
        <span v-if="detail.host" class="badge" :class="{ clickable: true }" @click="detail.host && emit('select', detail.host.id)">主机 {{ detail.host.name }}</span>
        <span class="badge">{{ shortText(detail.resource.statusText || detail.resource.status, 46) }}</span>
        <span v-if="detail.resource.installType !== 'direct'" class="badge">{{ installTypeLabel(detail.resource.installType) }}</span>
      </div>

      <div class="actions-row">
        <button class="ops-btn-ghost header-btn" :disabled="!detail.resource.enabled" @click="runTest">
          <Play :size="13" /><span>立即检测</span>
        </button>
        <button class="ops-btn-ghost header-btn" @click="emit('edit', detail.resource)">
          <Pencil :size="13" /><span>编辑</span>
        </button>
        <button class="ops-btn-ghost header-btn" @click="toggleEnabled">
          <component :is="detail.resource.enabled ? Activity : RefreshCw" :size="13" />
          <span>{{ detail.resource.enabled ? '停用采集' : '启用采集' }}</span>
        </button>
        <div class="spacer" />
        <button class="ops-btn-ghost danger header-btn" @click="removeResource">
          <Trash2 :size="13" /><span>删除</span>
        </button>
      </div>
      <div v-if="actionMsg" class="action-msg ops-mono-tag">{{ actionMsg }}</div>

      <!-- 核心信号 -->
      <div class="section-label ops-mono-tag">核心信号</div>
      <div class="signals">
        <div v-for="signal in signals" :key="signal.key" class="signal" :class="summaryToneClass(signal.tone)">
          <div class="signal-label ops-mono-tag">{{ signal.label }}</div>
          <div class="signal-value ops-mono">
            {{ fmt(signal.value, signal.precision) }}<span class="unit">{{ signal.unit }}</span>
          </div>
          <div v-if="signal.text" class="signal-text ops-mono-tag">{{ signal.text }}</div>
        </div>
        <div v-if="!signals.length" class="signal signal--empty">
          <div class="signal-label ops-mono-tag">暂无核心信号</div>
          <div class="signal-text ops-mono-tag">
            该类型 {{ detail.profile.dataPlane === 'probe' ? '只能探活' : '暂无指标定义' }}，
            {{ detail.profile.dataPlane === 'probe' ? '可通过 SSH 只读命令补充端口/磁盘健康度。' : '请检查采集日志。' }}
          </div>
        </div>
      </div>

      <!-- 未恢复告警 -->
      <div class="section-label ops-mono-tag">未恢复告警（{{ detail.alerts.length }}）</div>
      <div v-if="detail.alerts.length" class="alerts">
        <div v-for="alert in detail.alerts" :key="alert.id" class="alert-row">
          <AlertTriangle :size="13" :class="alert.level === 'critical' ? 'ops-tone-danger' : 'ops-tone-warn'" />
          <span class="alert-level ops-mono">{{ alertLevelLabel[alert.level] ?? alert.level }}</span>
          <span class="alert-msg">{{ alert.message }}</span>
          <span class="alert-time ops-mono">{{ fmtTime(alert.createTime) }}</span>
        </div>
      </div>
      <div v-else class="empty-line ops-mono-tag">无未恢复告警</div>

      <!-- 主趋势图 -->
      <div class="section-head">
        <div class="section-label ops-mono-tag">主趋势</div>
        <div class="chart-controls">
          <el-select v-model="activeMetric" class="metric-select" placeholder="选择指标">
            <el-option v-for="m in profile?.metrics ?? []" :key="m.key" :label="m.label" :value="m.key" />
          </el-select>
          <div class="range-group">
            <button
              v-for="opt in rangeOptions"
              :key="opt.key"
              class="range-btn ops-mono-tag"
              :class="{ active: range === opt.key }"
              @click="range = opt.key"
            >
              {{ opt.label }}
            </button>
          </div>
        </div>
      </div>
      <div class="trend-box ops-card">
        <MetricTrendChart
          v-if="trend"
          :points="trend.points"
          :unit="trend.unit"
          :precision="trend.precision"
          :warning="metricDef?.warning ?? null"
          :critical="metricDef?.critical ?? null"
          :empty-text="trendLoading ? '加载中…' : '该指标暂无采样数据（可能采集口径为探活 + SSH 辅助）'"
          :range="range"
        />
        <div v-else class="empty-line ops-mono-tag">暂无趋势</div>
      </div>

      <!-- 折叠：全部指标 -->
      <div class="collapse">
        <button class="collapse-head" @click="toggle('metrics')">
          <ChevronDown :size="14" :class="{ rotated: expanded.metrics }" />
          <span class="ops-mono-tag">全部指标（{{ detail.latest.length }}）</span>
        </button>
        <div v-if="expanded.metrics" class="collapse-body">
          <div v-if="!detail.latest.length" class="empty-line ops-mono-tag">暂无指标（检查采集日志或采集口径）</div>
          <table v-else class="metric-table">
            <thead>
              <tr>
                <th>指标</th>
                <th>当前值</th>
                <th>阈值</th>
                <th />
              </tr>
            </thead>
            <tbody>
              <tr v-for="metric in detail.latest" :key="metric.key">
                <td>{{ metric.label }}</td>
                <td class="ops-mono">{{ fmt(metric.value, metric.precision) }}{{ metric.unit }}</td>
                <td class="ops-mono-tag">
                  {{ detail.rules.find((r) => r.metricKey === metric.key)?.warning ?? '—' }} /
                  {{ detail.rules.find((r) => r.metricKey === metric.key)?.critical ?? '—' }}
                </td>
                <td>
                  <button class="link-btn ops-mono-tag" @click="activeMetric = metric.key">查看趋势</button>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>

      <!-- 折叠：告警规则 -->
      <div class="collapse">
        <button class="collapse-head" @click="toggle('rules')">
          <ChevronDown :size="14" :class="{ rotated: expanded.rules }" />
          <span class="ops-mono-tag">告警规则（{{ detail.rules.length }}）</span>
        </button>
        <div v-if="expanded.rules" class="collapse-body">
          <div class="rules-toolbar">
            <span class="ops-mono-tag ops-text-faint">阈值来自类型模板，可逐个调整；重置恢复模板建议值</span>
            <button class="ops-btn-ghost header-btn" @click="resetRules"><RefreshCw :size="12" /><span>重置建议值</span></button>
          </div>
          <div v-if="!detail.rules.length" class="empty-line ops-mono-tag">该类型没有可设阈值的指标</div>
          <div v-for="rule in detail.rules" :key="rule.id" class="rule-row">
            <span class="rule-name">{{ rule.metricLabel }}</span>
            <span class="rule-op ops-mono-tag">{{ rule.op === 'gte' ? '>' : '<' }}</span>
            <input v-model.number="ruleDrafts[rule.id]!.warning" class="ops-input rule-input" type="number" step="any" aria-label="warning 阈值" />
            <input v-model.number="ruleDrafts[rule.id]!.critical" class="ops-input rule-input" type="number" step="any" aria-label="critical 阈值" />
            <input v-model.number="ruleDrafts[rule.id]!.forSecs" class="ops-input rule-input rule-input--secs" type="number" min="0" step="10" aria-label="持续秒数" />
            <span class="ops-mono-tag">秒</span>
            <el-switch v-model="ruleDrafts[rule.id]!.enabled" size="small" />
            <button class="link-btn ops-mono-tag" :disabled="savingRuleId === rule.id" @click="saveRule(rule)">
              {{ savingRuleId === rule.id ? '保存中…' : '保存' }}
            </button>
          </div>
        </div>
      </div>

      <!-- 折叠：依赖关系 -->
      <div class="collapse">
        <button class="collapse-head" @click="toggle('deps')">
          <ChevronDown :size="14" :class="{ rotated: expanded.deps }" />
          <span class="ops-mono-tag">依赖关系</span>
        </button>
        <div v-if="expanded.deps" class="collapse-body">
          <div v-if="!detail.topologyAvailable" class="empty-line ops-mono-tag">依赖图不可用（图库打开失败），其余功能不受影响</div>
          <template v-else>
            <div class="dep-group">
              <div class="ops-mono-tag dep-title"><ArrowLeftRight :size="12" /> 下游（本资源依赖谁）</div>
              <div v-if="!detail.downstream.length" class="ops-mono-tag ops-text-faint">未登记依赖</div>
              <div v-for="node in detail.downstream" :key="node.id" class="dep-row">
                <span class="ops-dot" :class="node.nodeKind === 'workload' ? 'ops-dot--faint' : node.status === 'online' ? 'ops-dot--ok' : node.status === 'warning' ? 'ops-dot--warn' : 'ops-dot--danger'" />
                <button v-if="node.nodeKind === 'resource'" class="link-btn" @click="emit('select', node.id)">{{ node.name }}</button>
                <span v-else class="dep-name-readonly">{{ node.name }}</span>
                <span class="ops-mono-tag ops-text-faint">{{ node.typeLabel }}</span>
                <span v-if="node.origin === 'auto'" class="dep-auto ops-mono-tag">自动</span>
                <span v-else-if="node.origin === 'k8s'" class="dep-auto ops-mono-tag">K8s</span>
                <div class="spacer" />
                <button v-if="node.origin !== 'auto' && node.origin !== 'k8s'" class="link-btn danger" :disabled="depBusy" @click="removeDependency(node.id, 'down')">解除</button>
              </div>
            </div>
            <div class="dep-group">
              <div class="ops-mono-tag dep-title"><Link2 :size="12" /> 上游（谁依赖本资源：故障影响面）</div>
              <div v-if="!detail.upstream.length" class="ops-mono-tag ops-text-faint">没有登记依赖本资源的对象</div>
              <div v-for="node in detail.upstream" :key="node.id" class="dep-row">
                <span class="ops-dot" :class="node.nodeKind === 'workload' ? 'ops-dot--faint' : node.status === 'online' ? 'ops-dot--ok' : node.status === 'warning' ? 'ops-dot--warn' : 'ops-dot--danger'" />
                <button v-if="node.nodeKind === 'resource'" class="link-btn" @click="emit('select', node.id)">{{ node.name }}</button>
                <span v-else class="dep-name-readonly">{{ node.name }}</span>
                <span class="ops-mono-tag ops-text-faint">{{ node.typeLabel }}</span>
                <span v-if="node.origin === 'auto'" class="dep-auto ops-mono-tag">自动</span>
                <span v-else-if="node.origin === 'k8s'" class="dep-auto ops-mono-tag">K8s</span>
                <div class="spacer" />
                <button v-if="node.origin !== 'auto' && node.origin !== 'k8s'" class="link-btn danger" :disabled="depBusy" @click="removeDependency(node.id, 'up')">解除</button>
              </div>
            </div>
            <div class="dep-add">
              <el-select v-model="depTarget" class="dep-select" placeholder="选择被捕依赖的资源（本资源依赖它）">
                <el-option v-for="item in dependencyCandidates" :key="item.id" :label="`${item.name}（${item.typeLabel}）`" :value="item.id" />
              </el-select>
              <button class="ops-btn-ghost header-btn" :disabled="!depTarget || depBusy" @click="addDependency">新增依赖</button>
            </div>
          </template>
        </div>
      </div>

      <!-- 折叠：采集日志 -->
      <div class="collapse">
        <button class="collapse-head" @click="toggle('logs')">
          <ChevronDown :size="14" :class="{ rotated: expanded.logs }" />
          <span class="ops-mono-tag">采集日志（最近 {{ detail.collectLogs.length }} 条）</span>
        </button>
        <div v-if="expanded.logs" class="collapse-body">
          <div v-if="!detail.collectLogs.length" class="empty-line ops-mono-tag">暂无采集记录</div>
          <div v-for="log in detail.collectLogs" :key="log.id" class="log-row">
            <span class="ops-dot" :class="log.status === 'success' ? 'ops-dot--ok' : 'ops-dot--danger'" />
            <span class="ops-mono-tag log-time">{{ log.createTime ?? '' }}</span>
            <span class="ops-mono-tag">{{ log.status === 'success' ? '成功' : '失败' }}</span>
            <span class="ops-mono-tag">{{ log.durationMs }}ms · {{ log.metricsCount }} 项</span>
            <span class="log-cmd ops-mono">{{ log.error || log.command || '' }}</span>
          </div>
        </div>
      </div>

      <!-- 折叠：处置手册 -->
      <div class="collapse">
        <button class="collapse-head" @click="toggle('runbook')">
          <ChevronDown :size="14" :class="{ rotated: expanded.runbook }" />
          <span class="ops-mono-tag"><BookOpen :size="12" /> 该类型处置手册</span>
        </button>
        <div v-if="expanded.runbook" class="collapse-body">
          <div v-if="!detail.profile.runbook.length" class="empty-line ops-mono-tag">该类型暂无内置处置说明</div>
          <ol class="runbook">
            <li v-for="(line, i) in detail.profile.runbook" :key="i">{{ line }}</li>
          </ol>
        </div>
      </div>
    </div>
  </Drawer>
</template>

<style scoped lang="scss">
.detail {
  display: flex;
  flex-direction: column;
  gap: 14px;
  padding-bottom: 24px;
}

.state {
  padding: 32px 0;
  text-align: center;
  color: var(--app-text-tertiary);
  &.err {
    color: var(--app-danger);
  }
}

.conclusion {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 10px 12px;
  border-radius: var(--app-radius-sm);
  border: 1px solid var(--app-line-dark);
  font-size: 13px;
  line-height: 1.5;
  background: var(--app-bg-soft, var(--app-bg));
  &.tone--danger { border-color: var(--app-danger); }
  &.tone--warn { border-color: var(--app-warning); }
  &.tone--ok { border-color: var(--app-success); }
}

.meta-row {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  font-size: 12px;
  color: var(--app-text-tertiary);
  .badge {
    border: 1px solid var(--app-line-dark);
    border-radius: 999px;
    padding: 3px 10px;
    &.clickable { cursor: pointer; }
  }
}

.actions-row {
  display: flex;
  align-items: center;
  gap: 8px;
  .spacer { flex: 1; }
  .danger { color: var(--app-danger); }
}

.action-msg {
  font-size: 12px;
  color: var(--app-text-secondary);
}

.section-label {
  color: var(--app-text-secondary);
  font-size: 12px;
  letter-spacing: 0.06em;
}

.signals {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 10px;
}

.signal {
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  padding: 12px;
  background: var(--app-white);
  display: flex;
  flex-direction: column;
  gap: 6px;
  &.tone--danger { border-color: var(--app-danger); }
  &.tone--warn { border-color: var(--app-warning); }
  &--empty { grid-column: span 4; }
}

.signal-label {
  font-size: 11px;
  color: var(--app-text-tertiary);
}

.signal-value {
  font-size: 20px;
  font-weight: 600;
  line-height: 1.2;
  .unit {
    font-size: 12px;
    margin-left: 2px;
    color: var(--app-text-tertiary);
  }
}

.signal-text {
  font-size: 11px;
  color: var(--app-text-secondary);
}

.alerts {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.alert-row {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 13px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  padding: 8px 10px;
  .alert-level { font-size: 12px; }
  .alert-msg { flex: 1; }
  .alert-time { font-size: 11px; color: var(--app-text-tertiary); }
}

.empty-line {
  color: var(--app-text-tertiary);
  font-size: 12px;
  padding: 10px 0;
}

.section-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-top: 4px;
}

.chart-controls {
  display: flex;
  align-items: center;
  gap: 8px;
}

.metric-select { width: 190px; }

.range-group {
  display: inline-flex;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  overflow: hidden;
}

.range-btn {
  border: none;
  background: transparent;
  padding: 6px 10px;
  font-size: 12px;
  color: var(--app-text-secondary);
  cursor: pointer;
  transition: background 0.15s, color 0.15s;

  &:hover { background: var(--app-bg-hover); }
  &.active {
    background: var(--app-accent);
    color: var(--app-white);
  }
}

.trend-box {
  padding: 12px 14px;
}

.collapse {
  border-top: 1px solid var(--app-line-dark);
  padding-top: 6px;
}

.collapse-head {
  display: flex;
  align-items: center;
  gap: 6px;
  border: none;
  background: transparent;
  padding: 8px 0;
  cursor: pointer;
  color: var(--app-text);
  width: 100%;
  text-align: left;
  .rotated { transform: rotate(180deg); }
}

.collapse-body {
  padding: 6px 0 10px 20px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.metric-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 13px;

  th,
  td {
    text-align: left;
    padding: 8px 10px;
    border-bottom: 1px solid var(--app-line);
    font-weight: 500;
  }

  th {
    border-bottom-color: var(--app-line-dark);
    color: var(--app-text-secondary);
    font-size: 12px;
  }

  tbody tr:last-child td { border-bottom: none; }
}

.link-btn {
  border: none;
  background: transparent;
  color: var(--app-accent);
  cursor: pointer;
  font-size: 12px;
  padding: 0;
  &.danger { color: var(--app-danger); }
  &:disabled { opacity: 0.5; cursor: not-allowed; }
}

.rules-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.rule-row {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 13px;
  .rule-name { min-width: 120px; }
  .rule-op { color: var(--app-text-tertiary); }
}

.rule-input {
  width: 76px;
  padding: 4px 8px;
  font-size: 12px;
  &--secs { width: 64px; }
}

.dep-group {
  display: flex;
  flex-direction: column;
  gap: 4px;
  .dep-title { display: flex; align-items: center; gap: 4px; color: var(--app-text-tertiary); }
}

.dep-auto {
  font-size: 10px;
  padding: 0 5px;
  border-radius: 999px;
  border: 1px solid var(--app-line);
  color: var(--app-text-tertiary);
}

.dep-name-readonly {
  color: var(--app-text-secondary);
}

.dep-row {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 13px;
  .spacer { flex: 1; }
}

.dep-add {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 4px;
  .dep-select { width: 320px; }
}

.log-row {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 12px;
  .log-time { color: var(--app-text-tertiary); }
  .log-cmd {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--app-text-secondary);
  }
}

.runbook {
  margin: 0;
  padding-left: 18px;
  font-size: 13px;
  line-height: 1.8;
  color: var(--app-text-secondary);
}
</style>