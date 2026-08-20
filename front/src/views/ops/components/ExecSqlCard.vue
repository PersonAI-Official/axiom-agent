<script setup lang="ts">
import { computed, ref } from 'vue'
import { Database, Loader2, Copy, Check, ShieldCheck, ChevronRight } from 'lucide-vue-next'
import Badge from './Badge.vue'
import { riskMeta, type OpsTone } from '../meta'
import type { ExecStatus, RiskLevel, ToolCallInfo, ToolCallStatus } from '../types'

const props = defineProps<{
  tool: ToolCallInfo
}>()

const emit = defineEmits<{
  confirm: [messageId: string]
  cancel: [messageId: string]
}>()

// ---- 合并确认卡状态：待确认 / 已取消（确认信息与结果均挂在工具条目上，与执行卡片合并展示） ----
const awaitingConfirm = computed(
    () => !!props.tool.command?.messageId && !!props.tool.confirmPending
)
const cancelled = computed(() => props.tool.confirmResult?.status === 'cancelled')

const statusMeta: Record<ToolCallStatus, { label: string; tone: OpsTone }> = {
    running: { label: '运行中', tone: 'info' },
    detached_running: { label: '后台运行', tone: 'warn' },
    success: { label: '已完成', tone: 'ok' },
    failed: { label: '失败', tone: 'danger' },
}

/** 确认流结果状态元数据（取消/完成/失败覆盖工具 END 状态展示） */
const execResultMeta: Record<ExecStatus, { label: string; tone: OpsTone }> = {
    success: { label: '已完成', tone: 'ok' },
    failed: { label: '失败', tone: 'danger' },
    blocked: { label: '已拦截', tone: 'danger' },
    cancelled: { label: '已取消', tone: 'danger' },
    pending: { label: '执行中', tone: 'info' },
}

const statusLabel = computed(() => {
    if (awaitingConfirm.value) return '待确认'
    if (props.tool.confirmResult) return execResultMeta[props.tool.confirmResult.status].label
    return statusMeta[props.tool.status].label
})
const statusTone = computed<OpsTone>(() => {
    if (awaitingConfirm.value) return 'warn'
    if (props.tool.confirmResult) return execResultMeta[props.tool.confirmResult.status].tone
    return statusMeta[props.tool.status].tone
})
const isRunning = computed(() => !awaitingConfirm.value && props.tool.status === 'running')

// ---- 参数解析（TOOL_CALL_START.toolArgs，可能是对象或 JSON 字符串） ----
const parsedArgs = computed(() => {
    const a = props.tool.args
    if (!a) return null
    if (typeof a === 'string') {
        try {
            return JSON.parse(a) as Record<string, unknown>
        } catch {
            return null
        }
    }
    if (typeof a === 'object') return a as Record<string, unknown>
    return null
})

// SQL 文本（待确认时取确认流 payload；否则取工具参数）
const sqlText = computed(() => {
    const fromCommand = props.tool.command?.text?.trim()
    if (fromCommand) return fromCommand
    const sql = parsedArgs.value?.sql
    return typeof sql === 'string' ? sql.trim() : ''
})
const database = computed(() => {
    const db = parsedArgs.value?.database
    return typeof db === 'string' && db.trim() ? db.trim() : ''
})
// 意图说明（模型生成，通俗说明本次要执行什么）
const intentText = computed(() => {
    const fromCommand = props.tool.command?.intent?.trim()
    if (fromCommand) return fromCommand
    const intent = parsedArgs.value?.intent
    return typeof intent === 'string' ? intent.trim() : ''
})
// 目标数据源名（确认流 payload 携带）
const datasourceName = computed(() => props.tool.command?.serverNames?.join('、') || '')

// ---- 结构化结果（TOOL_CALL_END.result 为后端 OpsSqlResultVo JSON，可能带 "[execSql] " 前缀） ----
interface SqlResultVo {
    success?: boolean
    sqlType?: string
    risk?: string
    explanation?: string
    columns?: string[]
    rows?: Array<Record<string, unknown> | unknown[]>
    rowsAffected?: number
    truncated?: boolean
    durationMs?: number
    message?: string
    error?: string
}

const sqlResult = computed<SqlResultVo | null>(() => {
    const r = props.tool.result
    if (!r) return null
    try {
        const v = JSON.parse(r.replace(/^\[[^\]]*\]\s*/, '')) as unknown
        return v && typeof v === 'object' ? (v as SqlResultVo) : null
    } catch {
        return null
    }
})

// 风险等级（确认流 payload 优先，其次结果 VO；未评估或无法解析时为空）
const riskLevel = computed<RiskLevel | ''>(() => {
    const raw = props.tool.command?.risk ?? sqlResult.value?.risk ?? ''
    const v = raw.trim().toLowerCase()
    return v in riskMeta ? (v as RiskLevel) : ''
})
const riskInfo = computed(() => (riskLevel.value ? riskMeta[riskLevel.value as RiskLevel] : null))
// 风险判定说明 / SQL 解释（一句大白话）
const explanation = computed(
    () => props.tool.command?.explanation?.trim() || sqlResult.value?.explanation?.trim() || ''
)

// ---- 结果集表格（columns + rows 归一化：行可能是按列序的值数组或行对象） ----
const resultColumns = computed(() => sqlResult.value?.columns ?? [])
const resultRows = computed<unknown[][]>(() => {
    const vo = sqlResult.value
    if (!vo?.columns?.length || !Array.isArray(vo.rows)) return []
    return vo.rows.map((row) => {
        if (Array.isArray(row)) return row
        if (row && typeof row === 'object') {
            return vo.columns!.map((c) => (row as Record<string, unknown>)[c])
        }
        return [row]
    })
})

/** 单元格展示：null/undefined 显示 NULL，对象/数组 JSON 化，其余转字符串 */
function cellText(v: unknown): string {
    if (v === null || v === undefined) return 'NULL'
    if (typeof v === 'object') {
        try {
            return JSON.stringify(v)
        } catch {
            return String(v)
        }
    }
    return String(v)
}
const isNullCell = (v: unknown) => v === null || v === undefined

// 执行耗时（结果 VO 优先，其次确认流终态）
const durationMs = computed(
    () => sqlResult.value?.durationMs ?? props.tool.confirmResult?.duration
)

function onConfirm() {
    const id = props.tool.command?.messageId
    if (id) emit('confirm', id)
}

function onCancel() {
    const id = props.tool.command?.messageId
    if (id) emit('cancel', id)
}

// ---- 复制 SQL ----
const copied = ref(false)
async function copySql() {
    if (!sqlText.value) return
    try {
        await navigator.clipboard.writeText(sqlText.value)
        copied.value = true
        setTimeout(() => (copied.value = false), 1500)
    } catch {
    /* ignore */
    }
}
</script>

<template>
  <div class="sql-card" :class="`sql-card--${statusTone}`">
    <!-- 头部：图标 + 标题 + 风险标签 + 状态 + 耗时 -->
    <div class="sqlc-head">
      <Database :size="12" class="ops-tone-accent" />
      <span class="ops-mono sqlc-title">SQL 执行</span>
      <span v-if="sqlResult?.sqlType" class="ops-mono-tag sqlc-type-tag">{{ sqlResult.sqlType }}</span>
      <Badge v-if="riskLevel" kind="risk" :value="riskLevel" />
      <span
        class="ops-dot"
        :class="[
          `ops-dot--${statusTone}`,
          { 'ops-animate-breathe': isRunning || awaitingConfirm },
        ]"
      />
      <span class="ops-mono-tag" :class="`ops-tone-${statusTone}`">{{ statusLabel }}</span>
      <span v-if="durationMs !== undefined" class="ops-mono sqlc-duration">{{ durationMs }}ms</span>
    </div>

    <!-- 意图说明 -->
    <div v-if="intentText" class="sqlc-desc">{{ intentText }}</div>

    <!-- 危险等级与判定说明 -->
    <div
      v-if="riskInfo && explanation"
      class="sqlc-risk-desc"
      :class="`sqlc-risk-desc--${riskInfo.tone}`"
    >
      <ShieldCheck :size="12" />
      <span>{{ riskInfo.desc }}：{{ explanation }}</span>
    </div>

    <!-- 待确认：合并原 SQL 确认卡（目标 + 确认与取消按钮） -->
    <template v-if="awaitingConfirm">
      <div class="sqlc-confirm-hint">
        <ShieldCheck :size="12" />
        <span>该 SQL 需要人工确认后才会执行</span>
      </div>
      <div v-if="datasourceName || database" class="ops-mono sqlc-meta">
        <span v-if="datasourceName">数据源：{{ datasourceName }}</span>
        <span v-if="database">库：{{ database }}</span>
      </div>
      <div class="sqlc-confirm-actions">
        <button class="confirm-btn" type="button" @click="onConfirm">确认执行</button>
        <button class="cancel-btn" type="button" @click="onCancel">取消</button>
      </div>
    </template>

    <!-- SQL 文本 -->
    <div v-if="sqlText" class="sqlc-section">
      <div class="sqlc-section-head">
        <span class="ops-mono-tag ops-text-faint sqlc-label">SQL</span>
        <button class="sqlc-copy-btn" type="button" @click="copySql">
          <component :is="copied ? Check : Copy" :size="11" />
          {{ copied ? '已复制' : '复制' }}
        </button>
      </div>
      <pre class="ops-mono sqlc-pre sqlc-pre--sql">{{ sqlText }}</pre>
    </div>

    <!-- 执行结果（结构化展示） -->
    <template v-if="!awaitingConfirm">
      <!-- 已取消 -->
      <div v-if="cancelled" class="sqlc-section">
        <span class="ops-mono-tag ops-text-faint sqlc-label">结果</span>
        <div class="sqlc-note sqlc-note--warn">
          <ChevronRight :size="12" />
          <span>{{ tool.confirmResult?.output || '已取消，SQL 未执行' }}</span>
        </div>
      </div>
      <!-- 结构化结果（OpsSqlResultVo） -->
      <template v-else-if="sqlResult">
        <!-- 失败原因 -->
        <div v-if="sqlResult.error" class="sqlc-note sqlc-note--danger">
          <ChevronRight :size="12" />
          <span>{{ sqlResult.error }}</span>
        </div>
        <!-- 附加说明（kill/set 生效说明、拒绝原因等） -->
        <div v-else-if="sqlResult.message && !resultColumns.length" class="sqlc-note">
          <ChevronRight :size="12" />
          <span>{{ sqlResult.message }}</span>
        </div>
        <!-- 查询类：结果集表格 -->
        <div v-if="resultColumns.length" class="sqlc-section">
          <div class="sqlc-section-head">
            <span class="ops-mono-tag ops-text-faint sqlc-label">
              结果集（{{ resultRows.length }} 行{{ sqlResult.truncated ? '，已截断' : '' }}）
            </span>
          </div>
          <div class="sqlc-table-wrap">
            <table class="sqlc-table">
              <thead>
                <tr>
                  <th v-for="col in resultColumns" :key="col">{{ col }}</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="(row, ri) in resultRows" :key="ri">
                  <td
                    v-for="(cell, ci) in row"
                    :key="ci"
                    :class="{ 'sqlc-cell--null': isNullCell(cell) }"
                  >{{ cellText(cell) }}</td>
                </tr>
                <tr v-if="!resultRows.length">
                  <td class="sqlc-cell--empty" :colspan="resultColumns.length">（空结果）</td>
                </tr>
              </tbody>
            </table>
          </div>
          <div v-if="sqlResult.truncated" class="sqlc-note">
            <ChevronRight :size="12" />
            <span>结果集过大，已按上限截断，仅展示部分行</span>
          </div>
        </div>
        <!-- 写入/DDL：影响行数 -->
        <div
          v-else-if="sqlResult.rowsAffected !== undefined && sqlResult.rowsAffected !== null"
          class="sqlc-note"
        >
          <ChevronRight :size="12" />
          <span>影响行数：{{ sqlResult.rowsAffected }}</span>
        </div>
      </template>
      <!-- 解析失败兜底：原始结果 -->
      <div v-else-if="tool.result" class="sqlc-section">
        <span class="ops-mono-tag ops-text-faint sqlc-label">结果</span>
        <pre class="ops-mono sqlc-pre">{{ tool.result }}</pre>
      </div>
      <!-- 确认流终态先到（TOOL_CALL_END 未至）：先展示终态输出 -->
      <div v-else-if="tool.confirmResult?.output" class="sqlc-section">
        <span class="ops-mono-tag ops-text-faint sqlc-label">结果</span>
        <pre class="ops-mono sqlc-pre">{{ tool.confirmResult.output }}</pre>
      </div>
      <!-- 执行中 -->
      <div v-else-if="isRunning" class="sqlc-waiting">
        <Loader2 :size="12" class="ops-animate-spin" />
        正在执行…
      </div>
    </template>

    <!-- 元信息 -->
    <div
      v-if="!awaitingConfirm && (datasourceName || database)"
      class="ops-mono sqlc-meta"
    >
      <span v-if="datasourceName">数据源：{{ datasourceName }}</span>
      <span v-if="database">库：{{ database }}</span>
    </div>
  </div>
</template>

<style scoped lang="scss">
.sql-card {
  overflow: hidden;
  border-radius: var(--app-radius-sm);
  border: 1px solid var(--app-line-dark);
  border-left: 3px solid var(--app-text-tertiary);
  background: var(--app-white);
  padding: 10px 12px;
  display: flex;
  flex-direction: column;
  gap: 8px;

  &--info {
    border-left-color: var(--app-accent);
  }

  &--warn {
    border-left-color: var(--app-warning);
  }

  &--ok {
    border-left-color: var(--app-success, var(--app-accent));
  }

  &--danger {
    border-left-color: var(--app-danger);
  }
}

.sqlc-head {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.sqlc-title {
  font-size: 12px;
  font-weight: 600;
  color: var(--app-accent);
}

.sqlc-type-tag {
  border-radius: var(--app-radius-xs);
  background: rgba(var(--app-accent-rgb), 0.1);
  padding: 2px 6px;
  color: var(--app-accent);
}

.sqlc-duration {
  margin-left: auto;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.sqlc-desc {
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-secondary);
}

.sqlc-risk-desc {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line);
  background: var(--app-bg-muted);
  padding: 6px 10px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-secondary);

  &--danger {
    border-color: rgba(var(--app-danger-rgb), 0.35);
    background: rgba(var(--app-danger-rgb), 0.06);
    color: var(--app-danger);
  }

  &--warn {
    border-color: rgba(var(--app-warning-rgb), 0.35);
    background: rgba(var(--app-warning-rgb), 0.06);
    color: var(--app-warning);
  }

  &--ok {
    border-color: rgba(var(--app-success-rgb), 0.3);
    background: rgba(var(--app-success-rgb), 0.06);
    color: var(--app-success);
  }
}

.sqlc-confirm-hint {
  display: flex;
  align-items: center;
  gap: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-warning-rgb), 0.35);
  background: rgba(var(--app-warning-rgb), 0.08);
  padding: 6px 10px;
  font-size: 12px;
  color: var(--app-warning);
}

.sqlc-confirm-actions {
  display: flex;
  gap: 8px;
  justify-content: flex-end;
}

.confirm-btn {
  border: 1px solid var(--app-accent);
  border-radius: var(--app-radius-xs);
  background: var(--app-accent);
  padding: 4px 12px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-white);
  cursor: pointer;

  &:hover {
    opacity: 0.88;
  }
}

.cancel-btn {
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 4px 12px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-text-secondary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }
}

.sqlc-section {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.sqlc-section-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.sqlc-label {
  font-size: 12px;
}

.sqlc-pre {
  overflow-x: auto;
  margin: 0;
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  padding: 8px 10px;
  font-size: 12px;
  line-height: 1.55;
  color: var(--app-text-soft);
  white-space: pre-wrap;
  word-break: break-all;

  &--sql {
    border: 1px solid var(--app-line-dark);
    color: var(--app-text);
  }
}

.sqlc-table-wrap {
  max-height: 320px;
  overflow: auto;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);

  &::-webkit-scrollbar {
    width: 6px;
    height: 6px;
  }

  &::-webkit-scrollbar-thumb {
    border-radius: var(--app-radius-xs);
    background: rgba(var(--app-text-rgb), 0.18);
  }

  &::-webkit-scrollbar-track {
    background: transparent;
  }
}

.sqlc-table {
  width: 100%;
  border-collapse: collapse;
  font-family: var(--app-code-font-family);
  font-size: 12px;

  th,
  td {
    padding: 4px 10px;
    text-align: left;
    white-space: nowrap;
    max-width: 320px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  th {
    position: sticky;
    top: 0;
    background: var(--app-bg-muted);
    color: var(--app-text-secondary);
    font-weight: 600;
    border-bottom: 1px solid var(--app-line-dark);
  }

  td {
    color: var(--app-text-soft);
    border-bottom: 1px solid var(--app-line);
  }

  tbody tr:last-child td {
    border-bottom: none;
  }
}

.sqlc-cell--null {
  color: var(--app-text-tertiary);
  font-style: italic;
}

.sqlc-cell--empty {
  text-align: center;
  color: var(--app-text-tertiary);
}

.sqlc-note {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line);
  background: var(--app-bg-muted);
  padding: 6px 10px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-secondary);

  &--warn {
    border-color: rgba(var(--app-warning-rgb), 0.35);
    background: rgba(var(--app-warning-rgb), 0.06);
    color: var(--app-warning);
  }

  &--danger {
    border-color: rgba(var(--app-danger-rgb), 0.35);
    background: rgba(var(--app-danger-rgb), 0.06);
    color: var(--app-danger);
  }
}

.sqlc-waiting {
  display: flex;
  align-items: center;
  gap: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line);
  background: var(--app-bg-muted);
  padding: 12px;
  justify-content: center;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.sqlc-copy-btn {
  display: flex;
  align-items: center;
  gap: 4px;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 2px 6px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-text-secondary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }
}

.sqlc-meta {
  display: flex;
  gap: 12px;
  flex-wrap: wrap;
  font-size: 12px;
  color: var(--app-text-tertiary);
  word-break: break-all;
}
</style>
