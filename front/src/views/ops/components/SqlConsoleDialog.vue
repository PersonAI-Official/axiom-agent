<script setup lang="ts">
import { ref, computed, watch, onMounted, onUnmounted } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { Play, ShieldCheck, Loader2, ChevronLeft, ChevronRight } from 'lucide-vue-next'
import Modal from '../components/Modal.vue'
import Badge from '../components/Badge.vue'
import apiList from '@/api/apiList'
import type datasourceApi from '@/api/moudels/datasource'
import type {
    OpsDbCommandFinishedPayload,
    OpsDbCommandPendingPayload,
    OpsDbCommandResolvedPayload,
    OpsSqlExecRecord,
    OpsSqlResult,
} from '@/api/moudels/datasource'
import { useOpsDatasourcesStore, type Datasource } from '../stores/datasources'
import { parseMetricTime } from '../stores/servers'
import { formatFullTime, riskMeta, type OpsTone } from '../meta'
import type { RiskLevel } from '../types'

const props = defineProps<{
    modelValue: boolean
    datasource?: Datasource
}>()

const emit = defineEmits<{ 'update:modelValue': [value: boolean] }>()

const $api = apiList as { datasource: typeof datasourceApi }
const store = useOpsDatasourcesStore()

const isRedis = computed(() => props.datasource?.dbType === 'redis')

// ─── SQL 输入与执行 ─────────────────────────────────
const sql = ref('')
const running = ref(false)

// ─── 执行结果 ─────────────────────────────────
const result = ref<OpsSqlResult | null>(null)

/** 结果集列名：columns 缺失时从首行对象键推导 */
const resultColumns = computed<string[]>(() => {
    const r = result.value
    if (!r) return []
    if (r.columns?.length) return r.columns
    const rows = r.rows
    if (Array.isArray(rows) && rows.length && !Array.isArray(rows[0]) && typeof rows[0] === 'object') {
        return Object.keys(rows[0] as Record<string, unknown>)
    }
    return []
})

/** 结果集行归一化为按列序的值数组（兼容行对象/值数组两种返回） */
const resultRows = computed<unknown[][]>(() => {
    const r = result.value
    if (!r || !Array.isArray(r.rows)) return []
    const cols = resultColumns.value
    return (r.rows as unknown[]).map((row) => {
        if (Array.isArray(row)) return row
        if (row && typeof row === 'object') {
            return cols.map((c) => (row as Record<string, unknown>)[c])
        }
        return [row]
    })
})

function fmtCell(v: unknown): string {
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

// ─── 写操作 / DDL 人工确认卡片（ops_db_command_* 事件流，仿 RunCommandCard 确认模式）───
interface PendingConfirm {
    messageId: string
    sql: string
    risk?: string
    sqlType?: string
    execStrategy?: string
    /** confirmed = 已确认等待执行结果 / cancelled = 已取消 */
    state: 'pending' | 'confirmed' | 'cancelled'
    cancelReason?: string
}
const pendingConfirm = ref<PendingConfirm | null>(null)
const confirmRiskMeta = computed(() =>
    pendingConfirm.value?.risk ? riskMeta[pendingConfirm.value.risk as RiskLevel] : null,
)

function applyPendingPayload(p: OpsDbCommandPendingPayload) {
    // 仅处理当前数据源的待确认单；同 messageId 去重（execSql 同步返回与事件可能都到达）
    if (props.datasource && p.datasourceId !== props.datasource.id) return
    if (pendingConfirm.value?.messageId === p.messageId && pendingConfirm.value.state === 'pending') return
    pendingConfirm.value = {
        messageId: p.messageId,
        sql: p.sql,
        risk: p.risk,
        sqlType: p.sqlType,
        execStrategy: p.execStrategy,
        state: 'pending',
    }
}

async function confirmExec() {
    const p = pendingConfirm.value
    if (!p) return
    try {
        await $api.datasource.sqlConfirm(p.messageId)
        p.state = 'confirmed'
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

async function cancelExec() {
    const p = pendingConfirm.value
    if (!p) return
    let reason: string | undefined
    try {
        const r = await ElMessageBox.prompt(
            '选填：请输入取消原因（不填则默认「用户取消执行」）',
            '取消执行确认',
            {
                confirmButtonText: '确认取消',
                cancelButtonText: '不填写，直接取消',
                distinguishCancelAndClose: true,
                inputType: 'textarea',
                inputPlaceholder: '例如：影响范围不符、时机不对…（可不填）',
                inputValidator: () => true,
            },
        )
        reason = (r.value ?? '').trim() || undefined
    } catch (action) {
        if (action !== 'cancel') return // 用户放弃取消
    }
    try {
        await $api.datasource.sqlCancel(p.messageId, reason)
        p.state = 'cancelled'
        p.cancelReason = reason
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

async function runSql() {
    const ds = props.datasource
    const text = sql.value.trim()
    if (!ds || !text) {
        ElMessage.warning(isRedis.value ? '请输入 Redis 命令' : '请输入 SQL')
        return
    }
    running.value = true
    try {
        const res = await $api.datasource.execSql({
            datasourceId: ds.id,
            sql: text,
            intent: 'SQL 控制台手动执行',
        })
        if (res.needConfirm && res.messageId) {
            // 进入确认流：等待 ops_db_command_finished 事件补结果
            applyPendingPayload({
                messageId: res.messageId,
                datasourceId: ds.id,
                datasourceName: ds.name,
                sql: text,
                risk: res.risk,
                sqlType: res.sqlType,
            })
            result.value = null
        } else {
            result.value = res
            pendingConfirm.value = null
            reloadRecords()
        }
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        running.value = false
    }
}

// ─── ops_db_command_* 事件监听 ─────────────────────────────────
let unlisteners: UnlistenFn[] = []
onMounted(async () => {
    unlisteners = [
        await listen<OpsDbCommandPendingPayload>('ops_db_command_pending', (e) => applyPendingPayload(e.payload)),
        await listen<OpsDbCommandResolvedPayload>('ops_db_command_confirmed', (e) => {
            if (pendingConfirm.value?.messageId === e.payload.messageId) {
                pendingConfirm.value.state = 'confirmed'
            }
        }),
        await listen<OpsDbCommandResolvedPayload>('ops_db_command_cancelled', (e) => {
            if (pendingConfirm.value?.messageId === e.payload.messageId) {
                pendingConfirm.value.state = 'cancelled'
                pendingConfirm.value.cancelReason = e.payload.reason
            }
        }),
        await listen<OpsDbCommandFinishedPayload>('ops_db_command_finished', (e) => {
            const p = pendingConfirm.value
            if (!p || p.messageId !== e.payload.messageId) return
            // 终态：展示执行结果并关闭确认卡
            result.value = {
                status: e.payload.status,
                output: e.payload.output,
                rowsAffected: e.payload.rowsAffected,
                duration: e.payload.duration,
                risk: p.risk,
                sqlType: p.sqlType,
            }
            pendingConfirm.value = null
            reloadRecords()
        }),
    ]
})
onUnmounted(() => {
    unlisteners.forEach((u) => u())
    unlisteners = []
})

// ─── 执行记录（datasource_sql_list，按数据源/风险/状态筛选）───
const records = ref<OpsSqlExecRecord[]>([])
const recordsTotal = ref(0)
const recordsLoading = ref(false)
const recordPage = ref(1)
const recordSize = 10
const filterDatasourceId = ref('')
const filterRisk = ref('')
const filterStatus = ref('')

const recordTotalPages = computed(() => Math.max(1, Math.ceil(recordsTotal.value / recordSize)))

async function loadRecords() {
    recordsLoading.value = true
    try {
        const page = await $api.datasource.sqlList({
            datasourceId: filterDatasourceId.value || undefined,
            risk: filterRisk.value || undefined,
            status: filterStatus.value || undefined,
            page: recordPage.value,
            size: recordSize,
        })
        records.value = page.records
        recordsTotal.value = page.total
    } catch {
        records.value = []
        recordsTotal.value = 0
    } finally {
        recordsLoading.value = false
    }
}

function reloadRecords() {
    recordPage.value = 1
    loadRecords().catch(() => {})
}

watch([filterDatasourceId, filterRisk, filterStatus], reloadRecords)
watch(recordPage, () => loadRecords().catch(() => {}))

// 打开弹窗时初始化：确保数据源列表已加载、筛选默认当前数据源、拉取执行记录
watch(
    () => props.modelValue,
    async (open) => {
        if (!open) return
        sql.value = ''
        result.value = null
        pendingConfirm.value = null
        if (!store.datasources.length) {
            await store.load().catch(() => {})
        }
        filterDatasourceId.value = props.datasource?.id ?? ''
        reloadRecords()
    },
)

function riskTone(risk: string): OpsTone {
    return riskMeta[risk as RiskLevel]?.tone ?? 'faint'
}

function fmtRecordTime(r: OpsSqlExecRecord): string {
    return r.createTime ? formatFullTime(parseMetricTime(r.createTime)) : '-'
}
</script>

<template>
  <Modal
    :open="modelValue"
    :title="datasource ? `SQL 控制台 · ${datasource.name}` : 'SQL 控制台'"
    width="860px"
    @close="emit('update:modelValue', false)"
  >
    <div v-if="datasource" class="console-stack">
      <!-- 数据源信息 -->
      <div class="ops-mono-tag console-meta">
        <span>{{ datasource.dbType }}</span>
        <span v-if="datasource.dbType === 'sqlite'">{{ datasource.host }}</span>
        <span v-else>{{ datasource.host }}:{{ datasource.port }}</span>
        <span v-if="datasource.database">库 {{ datasource.database }}</span>
        <Badge kind="status" :value="datasource.status" />
      </div>

      <!-- Redis 命令模式提示 -->
      <div v-if="isRedis" class="console-redis-tip">
        Redis 数据源为命令模式：请输入命令而非 SQL，例如 <code>GET key</code>、<code>SCAN 0 MATCH user:*</code>、<code>INFO</code>；
        FLUSHALL / CONFIG SET 等高危命令将按 critical 处理并需人工确认。
      </div>

      <!-- SQL 输入 -->
      <div>
        <textarea
          v-model="sql"
          class="ops-input ops-mono sql-input"
          :placeholder="isRedis ? 'GET mykey' : 'SELECT * FROM table_name LIMIT 100;'"
          @keydown.ctrl.enter="runSql"
        />
        <div class="console-toolbar">
          <span class="ops-mono-tag ops-text-faint">Ctrl+Enter 执行；结果集按上限截断返回</span>
          <button class="ops-btn-primary header-btn" :disabled="running" @click="runSql">
            <Loader2 v-if="running" :size="13" class="ops-animate-spin" />
            <Play v-else :size="13" />
            {{ running ? '执行中…' : '执行' }}
          </button>
        </div>
      </div>

      <!-- 写操作 / DDL 确认卡片 -->
      <div v-if="pendingConfirm" class="confirm-card" :class="`confirm-card--${pendingConfirm.state}`">
        <div class="confirm-head">
          <ShieldCheck :size="13" />
          <span class="ops-mono confirm-title">
            {{ pendingConfirm.state === 'pending' ? '该 SQL 需要人工确认后才会执行'
              : pendingConfirm.state === 'confirmed' ? '已确认，执行中…'
              : '已取消执行' }}
          </span>
          <span v-if="pendingConfirm.risk" class="ops-mono-tag" :class="`ops-tone-${confirmRiskMeta?.tone ?? 'faint'}`">
            风险：{{ confirmRiskMeta?.label ?? pendingConfirm.risk }}
          </span>
          <span v-if="pendingConfirm.sqlType" class="ops-mono-tag ops-text-faint">{{ pendingConfirm.sqlType }}</span>
        </div>
        <pre class="ops-mono confirm-sql">{{ pendingConfirm.sql }}</pre>
        <div v-if="pendingConfirm.state === 'cancelled' && pendingConfirm.cancelReason" class="ops-mono-tag confirm-reason">
          取消原因：{{ pendingConfirm.cancelReason }}
        </div>
        <div v-if="pendingConfirm.state === 'pending'" class="confirm-actions">
          <button class="confirm-btn" @click="confirmExec">确认执行</button>
          <button class="cancel-btn" @click="cancelExec">取消</button>
        </div>
      </div>

      <!-- 执行结果 -->
      <div v-if="result" class="result-card">
        <div class="result-head">
          <Badge v-if="result.risk" kind="risk" :value="(result.risk as RiskLevel)" />
          <span class="ops-mono-tag" :class="result.status === 'success' ? 'ops-tone-ok' : 'ops-tone-danger'">
            {{ result.status === 'success' ? '执行成功' : result.status }}
          </span>
          <span v-if="result.rowsAffected !== undefined && result.rowsAffected !== null" class="ops-mono-tag ops-text-faint">
            影响 {{ result.rowsAffected }} 行
          </span>
          <span v-if="result.duration !== undefined" class="ops-mono-tag ops-text-faint">{{ result.duration }}ms</span>
        </div>
        <!-- 查询结果表格 -->
        <template v-if="resultRows.length">
          <div v-if="result.truncated" class="result-truncated-tip">
            结果集过大，已按上限 {{ result.maxRows ?? 'opsDbQueryMaxRows' }} 行截断返回
            <template v-if="result.totalRows !== undefined">（共 {{ result.totalRows }} 行）</template>
          </div>
          <div class="result-table-wrap">
            <table class="result-table">
              <thead>
                <tr>
                  <th v-for="c in resultColumns" :key="c" class="ops-mono-tag">{{ c }}</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="(row, i) in resultRows" :key="i">
                  <td v-for="(cell, j) in row" :key="j" class="ops-mono">{{ fmtCell(cell) }}</td>
                </tr>
              </tbody>
            </table>
          </div>
        </template>
        <pre v-else-if="result.output" class="ops-mono result-output">{{ result.output }}</pre>
        <div v-else class="ops-mono-tag ops-text-faint result-empty">（无结果集）</div>
      </div>

      <!-- 执行记录 -->
      <div class="records-block">
        <div class="records-head">
          <span class="ops-mono-tag records-title">执行记录</span>
          <div class="records-filters">
            <select v-model="filterDatasourceId" class="ops-input ops-mono filter-select">
              <option value="">全部数据源</option>
              <option v-for="d in store.datasources" :key="d.id" :value="d.id">{{ d.name }}</option>
            </select>
            <select v-model="filterRisk" class="ops-input ops-mono filter-select">
              <option value="">全部风险</option>
              <option v-for="(m, k) in riskMeta" :key="k" :value="k">{{ m.label }}</option>
            </select>
            <select v-model="filterStatus" class="ops-input ops-mono filter-select">
              <option value="">全部状态</option>
              <option value="success">成功</option>
              <option value="failed">失败</option>
              <option value="blocked">已拦截</option>
              <option value="cancelled">已取消</option>
            </select>
          </div>
        </div>
        <div class="result-table-wrap records-table-wrap">
          <table class="result-table">
            <thead>
              <tr>
                <th class="ops-mono-tag">时间</th>
                <th class="ops-mono-tag">SQL</th>
                <th class="ops-mono-tag">类型</th>
                <th class="ops-mono-tag">风险</th>
                <th class="ops-mono-tag">状态</th>
                <th class="ops-mono-tag">影响行</th>
                <th class="ops-mono-tag">耗时</th>
                <th class="ops-mono-tag">操作者</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="r in records" :key="r.id" :title="r.sqlText">
                <td class="ops-mono cell-nowrap">{{ fmtRecordTime(r) }}</td>
                <td class="ops-mono cell-sql">{{ r.sqlText }}</td>
                <td class="ops-mono cell-nowrap">{{ r.sqlType }}</td>
                <td><span class="ops-mono-tag" :class="`ops-tone-${riskTone(r.risk)}`">{{ riskMeta[r.risk as RiskLevel]?.label ?? r.risk }}</span></td>
                <td class="ops-mono cell-nowrap">{{ r.status }}</td>
                <td class="ops-mono cell-nowrap">{{ r.rowsAffected ?? '-' }}</td>
                <td class="ops-mono cell-nowrap">{{ r.duration }}ms</td>
                <td class="ops-mono cell-nowrap">{{ r.operator || '-' }}</td>
              </tr>
            </tbody>
          </table>
          <div v-if="!recordsLoading && !records.length" class="records-empty">暂无执行记录</div>
        </div>
        <div class="records-foot">
          <span class="ops-mono-tag">共 {{ recordsTotal }} 条</span>
          <div class="records-pager">
            <button class="pager-btn" :disabled="recordPage <= 1" @click="recordPage--">
              <ChevronLeft :size="13" />
            </button>
            <span class="ops-mono-tag">{{ recordPage }} / {{ recordTotalPages }}</span>
            <button class="pager-btn" :disabled="recordPage >= recordTotalPages" @click="recordPage++">
              <ChevronRight :size="13" />
            </button>
          </div>
        </div>
      </div>
    </div>
  </Modal>
</template>

<style scoped lang="scss">
.header-btn {
  height: 32px;
  padding: 0 12px;
  font-size: 12px;
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.console-stack {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.console-meta {
  display: flex;
  align-items: center;
  gap: 10px;
  color: var(--app-text-tertiary);
}

.console-redis-tip {
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-info-rgb), 0.3);
  background: rgba(var(--app-info-rgb), 0.06);
  padding: 8px 12px;
  font-size: 12px;
  color: var(--app-info);

  code {
    font-family: var(--app-code-font-family);
    background: rgba(var(--app-info-rgb), 0.12);
    border-radius: 3px;
    padding: 0 4px;
  }
}

.sql-input {
  width: 100%;
  min-height: 96px;
  padding: 10px 12px;
  font-size: 13px;
  line-height: 1.6;
  resize: vertical;
}

.console-toolbar {
  margin-top: 8px;
  display: flex;
  align-items: center;
  justify-content: space-between;
}

/* ─── 确认卡片（样式仿 RunCommandCard 确认区） ─── */
.confirm-card {
  border-radius: var(--app-radius-sm);
  border: 1px solid rgba(var(--app-warning-rgb), 0.35);
  background: rgba(var(--app-warning-rgb), 0.06);
  padding: 10px 12px;
  display: flex;
  flex-direction: column;
  gap: 8px;

  &--cancelled {
    border-color: var(--app-line-dark);
    background: var(--app-bg-muted);
  }
}

.confirm-head {
  display: flex;
  align-items: center;
  gap: 8px;
  color: var(--app-warning);
}

.confirm-card--cancelled .confirm-head {
  color: var(--app-text-tertiary);
}

.confirm-title {
  font-size: 12px;
  font-weight: 600;
}

.confirm-sql {
  margin: 0;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 8px 10px;
  font-size: 12px;
  line-height: 1.55;
  color: var(--app-text);
  white-space: pre-wrap;
  word-break: break-all;
}

.confirm-reason {
  color: var(--app-text-tertiary);
}

.confirm-actions {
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

/* ─── 执行结果 ─── */
.result-card {
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-white);
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.result-head {
  display: flex;
  align-items: center;
  gap: 10px;
}

.result-truncated-tip {
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-warning-rgb), 0.3);
  background: rgba(var(--app-warning-rgb), 0.06);
  padding: 6px 10px;
  font-size: 12px;
  color: var(--app-warning);
}

.result-table-wrap {
  overflow: auto;
  max-height: 260px;
  border: 1px solid var(--app-line);
  border-radius: var(--app-radius-xs);
}

.result-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 12px;

  th,
  td {
    padding: 6px 10px;
    text-align: left;
    border-bottom: 1px solid var(--app-line);
    white-space: nowrap;
  }

  th {
    position: sticky;
    top: 0;
    background: var(--app-bg-soft);
    color: var(--app-text-secondary);
    border-bottom: 1px solid var(--app-line-dark);
  }

  td {
    color: var(--app-text-soft);
  }
}

.result-output {
  margin: 0;
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  padding: 8px 10px;
  font-size: 12px;
  line-height: 1.55;
  color: var(--app-text-soft);
  white-space: pre-wrap;
  word-break: break-all;
  max-height: 260px;
  overflow-y: auto;
}

.result-empty {
  padding: 8px 0;
}

/* ─── 执行记录 ─── */
.records-block {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.records-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}

.records-title {
  font-weight: 600;
  color: var(--app-text);
}

.records-filters {
  display: flex;
  align-items: center;
  gap: 6px;
}

.filter-select {
  height: 28px;
  font-size: 12px;
  appearance: none;
  padding: 0 8px;
}

.records-table-wrap {
  max-height: 220px;
}

.cell-nowrap {
  white-space: nowrap;
}

.cell-sql {
  max-width: 260px;
  overflow: hidden;
  text-overflow: ellipsis;
}

.records-empty {
  padding: 24px 0;
  text-align: center;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.records-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.records-pager {
  display: flex;
  align-items: center;
  gap: 8px;
}

.pager-btn {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: transparent;
  color: var(--app-text-secondary);
  cursor: pointer;

  &:hover:not(:disabled) {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }

  &:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
}
</style>
