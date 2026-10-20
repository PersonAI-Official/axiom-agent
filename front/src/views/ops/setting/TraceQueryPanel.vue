<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { ElMessage } from 'element-plus'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { OpsTraceQueryVo, OpsTraceSearchParams } from '@/api/moudels/ops'

/**
 * 链路查询面板（智能体驱动）：自然语言查链路（agent 生成结构化参数并执行，回填可改）+
 * 高级结构化表单 + 原始地址控制台。解析通用适配：标准 Jaeger 格式（span 瀑布）+
 * 业务封装信封（data.traces / data.data / traces，字段候选自适应），认不出回退原始 JSON。
 */
const $api = apiList as { ops: typeof opsApi }
const loading = ref(false)

// ─── 自然语言查询 ───────────────────────────────────────
const nlText = ref('')
const nlLoading = ref(false)
const nlExplain = ref('')

// ─── 结构化高级表单（与 NL 生成同结构，回填可改） ────────
const form = ref<Required<Pick<OpsTraceSearchParams, 'service' | 'operation' | 'state' | 'limit' | 'lookbackMinutes'>> & { minDurationMs: number | undefined }>({
    service: '',
    operation: '',
    state: 'all',
    limit: 15,
    lookbackMinutes: 30,
    minDurationMs: undefined,
})

// ─── 原始地址控制台 ─────────────────────────────────────
const rawParams = ref('')
const showRawConsole = ref(false)

// ─── 结果 ───────────────────────────────────────────────
const result = ref<{ raw: string; truncated: boolean; elapsedMs: number; authScheme: string; requestUrl: string; explain?: string } | null>(null)
const expandedTraceId = ref('')
const viewRaw = ref(false)

// 会话内出现过的服务名（NL 上下文）
const seenServices = ref<string[]>([])

// ─── 服务列表（数据源拉取；业务封装端点因接口而异） ──────
const serviceOptions = ref<string[]>([])
const servicesSupported = ref(false)
const servicesLoading = ref(false)

async function loadServices() {
    if (servicesLoading.value) return
    try {
        servicesLoading.value = true
        const res = await $api.ops.traceServices()
        servicesSupported.value = res?.supported ?? false
        serviceOptions.value = res?.services ?? []
    } catch {
        servicesSupported.value = false
    } finally {
        servicesLoading.value = false
    }
}

/** 下拉选项 = 数据源服务列表 + 会话内出现过的服务名（去重） */
const serviceSelectOptions = computed(() => {
    const all = [...serviceOptions.value, ...seenServices.value]
    return [...new Set(all)]
})

function rememberService(s: string | undefined) {
    if (s && !seenServices.value.includes(s)) {
        seenServices.value = [s, ...seenServices.value].slice(0, 12)
    }
}

// 进入面板即拉取服务列表（标准 Jaeger 端点）；失败静默，用户仍可手输
onMounted(() => {
    void loadServices()
})

async function askNl() {
    const q = nlText.value.trim()
    if (!q) {
        ElMessage.warning('请描述要查询的链路，如：order-service 最近 10 分钟超过 500ms 的链路')
        return
    }
    try {
        nlLoading.value = true
        const res = await $api.ops.traceNlQuery(q, seenServices.value.length ? { services: seenServices.value } : undefined)
        if (res) {
            // 生成参数回填表单（可改再查）
            form.value.service = res.params.service ?? ''
            form.value.operation = res.params.operation ?? ''
            form.value.state = res.params.state ?? 'all'
            form.value.minDurationMs = res.params.minDurationMs
            form.value.limit = res.params.limit ?? 15
            form.value.lookbackMinutes = res.params.lookbackMinutes ?? 30
            nlExplain.value = res.explain
            result.value = {
                raw: res.raw,
                truncated: res.truncated,
                elapsedMs: 0,
                authScheme: res.authScheme,
                requestUrl: res.requestUrl,
                explain: res.explain,
            }
            expandedTraceId.value = ''
            viewRaw.value = false
            rememberService(res.params.service)
        }
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        nlLoading.value = false
    }
}

async function runSearch() {
    try {
        loading.value = true
        const req: OpsTraceSearchParams = {
            service: form.value.service.trim() || undefined,
            operation: form.value.operation.trim() || undefined,
            state: form.value.state,
            minDurationMs: form.value.minDurationMs || undefined,
            limit: form.value.limit,
            lookbackMinutes: form.value.lookbackMinutes,
        }
        const res = await $api.ops.traceSearch(req)
        if (res) {
            result.value = res
            expandedTraceId.value = ''
            viewRaw.value = false
            rememberService(req.service)
        }
    } catch {
        /* invokeCommand 已统一弹错（业务封装参数约束会带端点响应片段） */
    } finally {
        loading.value = false
    }
}

async function runRaw() {
    try {
        loading.value = true
        const res: OpsTraceQueryVo | null = await $api.ops.traceQuery(rawParams.value.trim() || undefined)
        if (res) {
            result.value = {
                raw: res.body,
                truncated: res.truncated,
                elapsedMs: res.elapsedMs,
                authScheme: res.authScheme,
                requestUrl: '',
            }
            expandedTraceId.value = ''
            viewRaw.value = false
        }
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        loading.value = false
    }
}

// ─── 通用解析：标准 Jaeger + 业务封装信封字段候选 ────────
interface JaegerSpan {
    spanID: string
    operationName: string
    startTime: number
    duration: number
    processID?: string
    references?: Array<{ refType?: string; spanID?: string }>
    tags?: Array<{ key: string; value: unknown }>
}
interface JaegerTrace {
    traceID: string
    spans?: JaegerSpan[]
    processes?: Record<string, { serviceName?: string }>
}

interface WaterfallSpan {
    spanID: string
    operation: string
    service: string
    leftPct: number
    widthPct: number
    durationMs: number
    depth: number
}
interface TraceRow {
    traceID: string
    service: string
    operation: string
    durationMs: number
    spanCount: number
    startText: string
    waterfall: WaterfallSpan[]
}

function pickField(t: Record<string, unknown>, keys: string[]): unknown {
    for (const k of keys) {
        const v = t[k]
        if (v !== undefined && v !== null && v !== '') return v
    }
    return undefined
}

function asNumber(v: unknown): number | undefined {
    if (typeof v === 'number' && Number.isFinite(v)) return v
    if (typeof v === 'string' && v.trim() && Number.isFinite(Number(v))) return Number(v)
    return undefined
}

/** 时间戳单位自适应：>1e15 → 微秒，>1e12 → 毫秒，>1e9 → 秒，否则原样（毫秒） */
function toMs(v: number): number {
    if (v > 1e15) return Math.round(v / 1000)
    if (v > 1e12) return v
    if (v > 1e9) return v * 1000
    return v
}

/** 耗时单位自适应：键名含 Ms/Millis → 毫秒；值 > 1e7 → 微秒；否则毫秒 */
function durationToMs(v: number, key: string): number {
    if (/ms|millis/i.test(key)) return v
    if (v > 1e7) return Math.round(v / 1000)
    return v
}

function extractTraceArray(raw: string): JaegerTrace[] | null {
    let body: unknown
    try {
        body = JSON.parse(raw)
    } catch {
        return null
    }
    const candidates: unknown[] = []
    if (body && typeof body === 'object') {
        const b = body as Record<string, unknown>
        const d = b.data as Record<string, unknown> | undefined
        candidates.push(b.data, d?.data, d?.traces, b.traces, d?.results, b.results)
    }
    for (const c of candidates) {
        if (!Array.isArray(c)) continue
        // 空数组也算识别成功（区分「无数据」与「结构未知」）
        if (!c.length || typeof c[0] === 'object') return c as JaegerTrace[]
    }
    return null
}

/** 非标准形状的 trace 对象：字段候选自适应（业务封装/其他协议） */
function normalizeTrace(t: Record<string, unknown>): TraceRow | null {
    const id = pickField(t, ['traceId', 'traceID', 'trace_id', 'segmentId', 'segment_id', 'id', 'trace_key'])
    if (id === undefined) return null
    const service = String(pickField(t, ['service', 'serviceName', 'serviceCode', 'app', 'application']) ?? '')
    const operation = String(pickField(t, ['operationName', 'endpointName', 'operation', 'endpoint', 'name', 'method']) ?? '(未知操作)')
    const durationRaw = pickField(t, ['durationMs', 'duration', 'cost', 'costTime', 'latency', 'elapsed', 'elapsedMs', 'durationTime'])
    const durationMs = asNumber(durationRaw) !== undefined && durationRaw !== undefined
        ? durationToMs(asNumber(durationRaw)!, String(durationRaw instanceof Object ? '' : Object.keys(t).find((k) => t[k] === durationRaw) ?? ''))
        : undefined
    const startRaw = asNumber(pickField(t, ['startTime', 'start', 'timestamp', 'beginTime', 'time', 'startTimeMs']))
    // span 列表（业务封装带 span 数组时也可渲染瀑布）
    const spansRaw = pickField(t, ['spans', 'segments', 'spanList'])
    let waterfall: WaterfallSpan[] = []
    let spanCount = 0
    if (Array.isArray(spansRaw) && spansRaw.length && typeof spansRaw[0] === 'object') {
        const spans = (spansRaw as Record<string, unknown>[]).map((s) => {
            const sStart = asNumber(pickField(s, ['startTime', 'start', 'timestamp', 'beginTime']))
            const sDurKey = String(Object.keys(s).find((k) => ['durationMs', 'duration', 'cost', 'costTime', 'latency'].includes(k)) ?? 'duration')
            const sDur = asNumber(pickField(s, ['durationMs', 'duration', 'cost', 'costTime', 'latency'])) ?? 0
            return {
                spanID: String(pickField(s, ['spanId', 'spanID', 'span_id', 'segmentId', 'id']) ?? Math.random().toString(36).slice(2)),
                operation: String(pickField(s, ['operationName', 'endpointName', 'operation', 'endpoint', 'name']) ?? '(未命名)'),
                service: String(pickField(s, ['service', 'serviceName', 'serviceCode', 'app']) ?? service),
                startMs: sStart !== undefined ? toMs(sStart) : 0,
                durationMs: durationToMs(sDur, sDurKey),
                refs: s.references ?? s.refs ?? [],
            }
        })
        spanCount = spans.length
        if (spans.length > 1 || (spans.length === 1 && spans[0].durationMs > 0)) {
            const minStart = Math.min(...spans.map((s) => s.startMs))
            const maxEnd = Math.max(...spans.map((s) => s.startMs + s.durationMs))
            const total = Math.max(maxEnd - minStart, 1)
            waterfall = spans
                .sort((a, b) => a.startMs - b.startMs)
                .map((s) => ({
                    spanID: s.spanID,
                    operation: s.operation,
                    service: s.service,
                    leftPct: ((s.startMs - minStart) / total) * 100,
                    widthPct: Math.max((s.durationMs / total) * 100, 0.5),
                    durationMs: s.durationMs,
                    depth: 0,
                }))
        }
    }
    const startText = startRaw !== undefined ? fmtTime(toMs(startRaw)) : '—'
    return {
        traceID: String(id),
        service,
        operation,
        durationMs: durationMs ?? 0,
        spanCount,
        startText,
        waterfall,
    }
}

function rootSpan(spans: JaegerSpan[]): JaegerSpan | undefined {
    const noRefs = spans.find((s) => !s.references?.length)
    return noRefs ?? [...spans].sort((a, b) => a.startTime - b.startTime)[0]
}

function fmtTime(ms: number): string {
    const d = new Date(ms)
    const p = (n: number, w = 2) => String(n).padStart(w, '0')
    return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`
}

const MAX_TRACES = 50

const traces = computed<TraceRow[]>(() => {
    if (!result.value) return []
    const arr = extractTraceArray(result.value.raw)
    if (!arr) return []
    const rows: TraceRow[] = []
    for (const t of arr.slice(0, MAX_TRACES)) {
        if (typeof t.traceID === 'string' && t.traceID) {
            // 标准 Jaeger 形状
            const spans = t.spans ?? []
            const root = rootSpan(spans)
            const serviceName = (pid: string | undefined) => (pid && t.processes?.[pid]?.serviceName) || ''
            const minStart = spans.length ? Math.min(...spans.map((s) => s.startTime)) : 0
            const maxEnd = spans.length ? Math.max(...spans.map((s) => s.startTime + s.duration)) : 0
            const total = Math.max(maxEnd - minStart, 1)
            const byId = new Map(spans.map((s) => [s.spanID, s]))
            const depthOf = (s: JaegerSpan, guard = 0): number => {
                const parent = s.references?.find((r) => r.spanID && byId.has(r.spanID))
                if (!parent || guard > 32) return 0
                const p = byId.get(parent.spanID!)
                return p ? depthOf(p, guard + 1) + 1 : 0
            }
            const waterfall: WaterfallSpan[] = [...spans]
                .sort((a, b) => a.startTime - b.startTime)
                .map((s) => ({
                    spanID: s.spanID,
                    operation: s.operationName || '(未命名)',
                    service: serviceName(s.processID),
                    leftPct: ((s.startTime - minStart) / total) * 100,
                    widthPct: Math.max((s.duration / total) * 100, 0.5),
                    durationMs: Math.round((s.duration / 1000) * 100) / 100,
                    depth: depthOf(s),
                }))
            const row: TraceRow = {
                traceID: t.traceID,
                service: serviceName(root?.processID),
                operation: root?.operationName || '(未知操作)',
                durationMs: root ? Math.round((root.duration / 1000) * 100) / 100 : Math.round((total / 1000) * 100) / 100,
                spanCount: spans.length,
                startText: minStart ? fmtTime(minStart / 1000) : '—',
                waterfall,
            }
            rows.push(row)
            rememberService(row.service)
        } else if (typeof t === 'object' && t !== null) {
            // 业务封装/其他形状：字段候选自适应
            const row = normalizeTrace(t as unknown as Record<string, unknown>)
            if (row) rows.push(row)
        }
    }
    return rows
})

/** 响应可识别但为空数组：时间范围内无链路 */
const emptyResult = computed(() => {
    if (!result.value) return false
    const arr = extractTraceArray(result.value.raw)
    return arr !== null && arr.length === 0
})

const parseFailed = computed(() => {
    if (!result.value) return false
    return traces.value.length === 0 && !emptyResult.value
})

const MAX_WATERFALL_SPANS = 30

function prettyBody(raw: string): string {
    try {
        return JSON.stringify(JSON.parse(raw), null, 2)
    } catch {
        return raw
    }
}

function toggleExpand(traceId: string) {
    expandedTraceId.value = expandedTraceId.value === traceId ? '' : traceId
}

function durationText(ms: number): string {
    return ms >= 1000 ? `${(ms / 1000).toFixed(2)} s` : `${ms} ms`
}
</script>

<template>
  <div class="trace-query-panel">
    <!-- 自然语言查询：智能体生成结构化参数并执行 -->
    <div class="nl-bar">
      <el-input
        v-model="nlText"
        placeholder="用自然语言查链路，如：order-service 最近 10 分钟超过 500ms 的链路"
        clearable
        @keyup.enter="askNl"
      />
      <el-button type="primary" :loading="nlLoading" @click="askNl">问一问</el-button>
    </div>
    <div v-if="nlExplain" class="nl-explain">智能体：{{ nlExplain }}</div>

    <!-- 结构化高级表单：与智能体生成同结构，回填后可改再查 -->
    <el-form label-width="110px" label-position="left" :disabled="loading || nlLoading" class="adv-form">
      <el-form-item label="服务">
        <el-select
          v-model="form.service"
          class="service-select"
          :placeholder="servicesSupported ? '选择服务，可输入过滤；留空查全部服务' : '服务名，留空查全部服务'"
          clearable
          filterable
          allow-create
          default-first-option
          :loading="servicesLoading"
          @visible-change="(v: boolean) => v && !serviceOptions.length && servicesSupported && loadServices()"
        >
          <el-option v-for="s in serviceSelectOptions" :key="s" :label="s" :value="s" />
        </el-select>
      </el-form-item>
      <el-form-item label="操作（可选）">
        <el-input v-model="form.operation" placeholder="接口/操作名，可空" clearable @keyup.enter="runSearch" />
      </el-form-item>
      <el-form-item label="条件">
        <el-select v-model="form.state" style="width: 110px">
          <el-option label="全部" value="all" />
          <el-option label="仅报错" value="error" />
          <el-option label="仅成功" value="success" />
        </el-select>
        <el-input-number
          v-model="form.minDurationMs"
          :min="0"
          :step="100"
          controls-position="right"
          placeholder="最小耗时 ms"
          style="width: 150px; margin-left: 8px"
        />
        <span class="cond-unit">ms 起的链路</span>
        <el-input-number v-model="form.lookbackMinutes" :min="1" :max="1440" controls-position="right" style="width: 110px; margin-left: 8px" />
        <span class="cond-unit">分钟内</span>
        <el-input-number v-model="form.limit" :min="1" :max="100" controls-position="right" style="width: 96px; margin-left: 8px" />
        <span class="cond-unit">条</span>
        <el-button type="primary" :loading="loading" class="run-btn" @click="runSearch">查询</el-button>
      </el-form-item>
    </el-form>

    <!-- 原始地址控制台：探索响应结构用 -->
    <div class="raw-console">
      <button class="ops-btn-ghost raw-console-toggle" @click="showRawConsole = !showRawConsole">
        {{ showRawConsole ? '收起原始请求' : '高级：原始地址请求' }}
      </button>
      <div v-if="showRawConsole" class="raw-console-body">
        <el-input
          v-model="rawParams"
          placeholder="可空 = 直接 GET 地址；如 service=order-svc&limit=20"
          clearable
          @keyup.enter="runRaw"
        />
        <el-button :loading="loading" class="raw-run" @click="runRaw">执行</el-button>
        <div class="form-hint">原始 query 串拼在已保存的链路查询地址后（? 或 &amp; 自动衔接）；响应按通用解析展示</div>
      </div>
    </div>

    <div v-if="result" class="result-block">
      <div class="result-meta">
        <span v-if="result.elapsedMs">耗时 {{ result.elapsedMs }}ms ·</span>
        鉴权 {{ result.authScheme || '无' }}
        <span v-if="result.requestUrl" class="req-url" :title="result.requestUrl">· {{ result.requestUrl }}</span>
        <span v-if="result.truncated" class="truncated-tag">（响应体已截断）</span>
        <button v-if="!parseFailed" class="ops-btn-ghost raw-toggle" @click="viewRaw = !viewRaw">
          {{ viewRaw ? '链路视图' : '原始 JSON' }}
        </button>
      </div>

      <template v-if="traces.length && !viewRaw">
        <div class="result-meta">共解析出 {{ traces.length }} 条链路，点行展开 span 瀑布</div>
        <div class="trace-list">
          <div v-for="t in traces" :key="t.traceID" class="trace-item">
            <div class="trace-row" @click="toggleExpand(t.traceID)">
              <span class="trace-id ops-mono">{{ t.traceID }}</span>
              <span class="trace-op" :title="t.operation">{{ t.operation }}</span>
              <span class="trace-service">{{ t.service || '—' }}</span>
              <span class="ops-mono trace-duration">{{ t.durationMs ? durationText(t.durationMs) : '—' }}</span>
              <span class="trace-spans">{{ t.spanCount ? `${t.spanCount} span` : '' }}</span>
              <span class="trace-start ops-mono">{{ t.startText }}</span>
            </div>
            <div v-if="expandedTraceId === t.traceID && t.waterfall.length" class="waterfall">
              <div
                v-for="s in t.waterfall.slice(0, MAX_WATERFALL_SPANS)"
                :key="s.spanID"
                class="wf-row"
                :style="{ paddingLeft: `${Math.min(s.depth, 8) * 14}px` }"
              >
                <span class="wf-name" :title="`${s.service ? s.service + ' / ' : ''}${s.operation}`">{{ s.operation }}</span>
                <div class="wf-track">
                  <div class="wf-bar" :style="{ marginLeft: `${s.leftPct}%`, width: `${s.widthPct}%` }"></div>
                </div>
                <span class="ops-mono wf-duration">{{ durationText(s.durationMs) }}</span>
              </div>
              <div v-if="t.waterfall.length > MAX_WATERFALL_SPANS" class="wf-more">
                其余 {{ t.waterfall.length - MAX_WATERFALL_SPANS }} 个 span 未展示
              </div>
            </div>
          </div>
        </div>
      </template>
      <template v-else>
        <div v-if="emptyResult && !viewRaw" class="empty-hint">该时间范围内没有链路记录</div>
        <div v-else-if="parseFailed && !viewRaw" class="parse-hint">无法按已知结构解析响应，展示原始 JSON（可在「配置」中调整请求模板或反馈响应结构）</div>
        <pre class="ops-mono json-view">{{ prettyBody(result.raw) }}</pre>
      </template>
    </div>
    <div v-else class="empty-tip">
      描述你想看的链路，智能体生成查询；也可用高级表单或原始地址请求
    </div>
  </div>
</template>

<style scoped>
.trace-query-panel { padding: 8px 0; }

.nl-bar { display: flex; gap: 8px; margin-bottom: 6px; }
.nl-explain {
  font-size: 12px;
  color: var(--app-info, var(--el-color-primary));
  margin-bottom: 8px;
  line-height: 1.7;
}

.adv-form { margin-bottom: 4px; }
.cond-unit { font-size: 12px; color: var(--app-text-tertiary); margin-left: 4px; }
.run-btn { margin-left: 12px; }

.raw-console { margin: 4px 0 8px; }
.raw-console-toggle { height: 24px; padding: 0 8px; font-size: 12px; }
.raw-console-body { margin-top: 6px; display: flex; flex-direction: column; gap: 6px; }
.raw-run { align-self: flex-start; }
.form-hint { font-size: 12px; color: var(--el-text-color-placeholder); line-height: 1.7; }

.result-block { margin-top: 16px; }
.result-meta { font-size: 12px; color: var(--el-text-color-secondary); margin-bottom: 8px; display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
.req-url { max-width: 420px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--app-text-tertiary); }
.truncated-tag { color: var(--el-color-warning); }
.raw-toggle { height: 24px; padding: 0 8px; font-size: 12px; }
.parse-hint { font-size: 12px; color: var(--el-color-warning); margin-bottom: 8px; }
.empty-hint { font-size: 12px; color: var(--app-text-secondary, var(--el-text-color-secondary)); margin-bottom: 8px; }
.service-select { width: 100%; }

.trace-list { display: flex; flex-direction: column; gap: 6px; }
.trace-item {
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs, 4px);
  background: var(--app-bg-muted, transparent);
  overflow: hidden;
}
.trace-row {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 8px 12px;
  cursor: pointer;
}
.trace-row:hover { background: rgba(var(--app-accent-rgb, 59 130 246), 0.05); }
.trace-id { flex: 0 0 200px; font-size: 12px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.trace-op { flex: 1 1 auto; font-size: 13px; font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.trace-service { flex: 0 0 130px; font-size: 12px; color: var(--app-text-secondary); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.trace-duration { flex: 0 0 84px; text-align: right; font-size: 12px; font-weight: 600; font-variant-numeric: tabular-nums; }
.trace-spans { flex: 0 0 70px; font-size: 12px; color: var(--app-text-tertiary); }
.trace-start { flex: 0 0 150px; font-size: 12px; color: var(--app-text-tertiary); }

.waterfall {
  border-top: 1px solid var(--app-line-dark);
  padding: 8px 12px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.wf-row { display: flex; align-items: center; gap: 10px; }
.wf-name {
  flex: 0 0 240px;
  font-size: 12px;
  color: var(--app-text-secondary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.wf-track {
  flex: 1 1 auto;
  height: 14px;
  background: rgba(127, 127, 127, 0.08);
  border-radius: 3px;
  overflow: hidden;
}
.wf-bar {
  height: 100%;
  background: var(--app-accent, var(--el-color-primary));
  border-radius: 3px;
  min-width: 2px;
}
.wf-duration { flex: 0 0 76px; text-align: right; font-size: 11px; color: var(--app-text-tertiary); font-variant-numeric: tabular-nums; }
.wf-more { font-size: 12px; color: var(--app-text-tertiary); padding-left: 14px; }

.json-view {
    margin: 0;
    padding: 12px 16px;
    background: var(--el-fill-light);
    border-radius: 6px;
    font-size: 12px;
    line-height: 1.6;
    max-height: 420px;
    overflow: auto;
    white-space: pre-wrap;
    word-break: break-all;
}
.empty-tip { margin-top: 16px; font-size: 13px; color: var(--el-text-color-placeholder); }
</style>
