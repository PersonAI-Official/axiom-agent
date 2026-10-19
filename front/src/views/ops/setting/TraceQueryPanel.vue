<script setup lang="ts">
import { ref, computed } from 'vue'
import { ElMessage } from 'element-plus'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { OpsTraceQueryVo } from '@/api/moudels/ops'

/**
 * 链路查询面板：按 Jaeger 标准格式（{data:[{traceID, spans:[...]}]}）解析为
 * trace 列表 + span 瀑布图；兼容业务封装信封（data.data）；解析失败回退原始 JSON 展示。
 * startTime / duration 均为微秒（Jaeger HTTP API 惯例）。
 */
const $api = apiList as { ops: typeof opsApi }
const loading = ref(false)
const params = ref('')
const result = ref<OpsTraceQueryVo | null>(null)
const expandedTraceId = ref('')
const viewRaw = ref(false)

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
        candidates.push(b.data, (b.data as Record<string, unknown> | undefined)?.data, b.traces)
    }
    for (const c of candidates) {
        if (Array.isArray(c) && c.length && typeof c[0] === 'object') return c as JaegerTrace[]
    }
    return null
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

const MAX_TRACES = 20

const traces = computed<TraceRow[]>(() => {
    if (!result.value) return []
    const raw = extractTraceArray(result.value.body)
    if (!raw) return []
    return raw.slice(0, MAX_TRACES).map((t) => {
        const spans = t.spans ?? []
        const root = rootSpan(spans)
        const serviceName = (pid: string | undefined) => (pid && t.processes?.[pid]?.serviceName) || ''
        const minStart = spans.length ? Math.min(...spans.map((s) => s.startTime)) : 0
        const maxEnd = spans.length ? Math.max(...spans.map((s) => s.startTime + s.duration)) : 0
        const total = Math.max(maxEnd - minStart, 1)
        // span 瀑布：按父子链计算层级，条形位置按时间占比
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
        return {
            traceID: t.traceID,
            service: serviceName(root?.processID),
            operation: root?.operationName || '(未知操作)',
            durationMs: root ? Math.round((root.duration / 1000) * 100) / 100 : Math.round((total / 1000) * 100) / 100,
            spanCount: spans.length,
            startText: minStart ? fmtTime(minStart / 1000) : '—',
            waterfall,
        }
    })
})

const MAX_WATERFALL_SPANS = 30

function prettyBody(raw: string): string {
    try {
        return JSON.stringify(JSON.parse(raw), null, 2)
    } catch {
        return raw
    }
}

async function run() {
    try {
        loading.value = true
        // 已保存的链路查询地址直接 GET（可带 query 参数）；业务失败由 invokeCommand 统一弹错
        const res = await $api.ops.traceQuery(params.value.trim() || undefined)
        result.value = res
        expandedTraceId.value = ''
        viewRaw.value = false
        if (res && res.statusCode >= 200 && res.statusCode < 300) {
            ElMessage.success(`请求完成：HTTP ${res.statusCode}，耗时 ${res.elapsedMs}ms`)
        } else if (res) {
            ElMessage.warning(`已连通但返回 HTTP ${res.statusCode}`)
        }
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        loading.value = false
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
    <el-form label-width="140px" label-position="left" :disabled="loading">
      <el-form-item label="Query 参数">
        <el-input
          v-model="params"
          placeholder="可空 = 直接 GET 地址；如 service=order-svc&limit=20"
          clearable
          @keyup.enter="run"
        />
        <div class="form-hint">原始 query 串拼在已保存的链路查询地址后（? 或 &amp; 自动衔接）</div>
      </el-form-item>
      <el-form-item>
        <el-button type="primary" :loading="loading" @click="run">执行请求</el-button>
      </el-form-item>
    </el-form>

    <div v-if="result" class="result-block">
      <div class="result-meta">
        HTTP {{ result.statusCode }} · 耗时 {{ result.elapsedMs }}ms · 鉴权 {{ result.authScheme || '无' }}
        <span v-if="result.truncated" class="truncated-tag">（响应体已截断 200K 字符）</span>
        <button v-if="traces.length" class="ops-btn-ghost raw-toggle" @click="viewRaw = !viewRaw">
          {{ viewRaw ? '链路视图' : '原始 JSON' }}
        </button>
      </div>

      <template v-if="traces.length && !viewRaw">
        <div class="result-meta">共解析出 {{ traces.length }} 条链路（Jaeger 标准格式），点行展开 span 瀑布</div>
        <div class="trace-list">
          <div v-for="t in traces" :key="t.traceID" class="trace-item">
            <div class="trace-row" @click="toggleExpand(t.traceID)">
              <span class="trace-id ops-mono">{{ t.traceID }}</span>
              <span class="trace-op" :title="t.operation">{{ t.operation }}</span>
              <span class="trace-service">{{ t.service || '—' }}</span>
              <span class="ops-mono trace-duration">{{ durationText(t.durationMs) }}</span>
              <span class="trace-spans">{{ t.spanCount }} span</span>
              <span class="trace-start ops-mono">{{ t.startText }}</span>
            </div>
            <div v-if="expandedTraceId === t.traceID" class="waterfall">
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
        <pre class="ops-mono json-view">{{ prettyBody(result.body) }}</pre>
      </template>
    </div>
    <div v-else class="empty-tip">
      按已保存的链路查询地址发起 GET：Jaeger 标准格式自动解析为链路列表与 span 瀑布，其他格式回退原始 JSON 展示
    </div>
  </div>
</template>

<style scoped>
.trace-query-panel { padding: 8px 0; }
.form-hint { margin-top: 6px; font-size: 12px; color: var(--el-text-color-placeholder); line-height: 1.7; }
.result-block { margin-top: 16px; }
.result-meta { font-size: 12px; color: var(--el-text-color-secondary); margin-bottom: 8px; display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
.truncated-tag { color: var(--el-color-warning); }
.raw-toggle { height: 24px; padding: 0 8px; font-size: 12px; }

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
