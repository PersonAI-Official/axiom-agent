<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { QuestionFilled } from '@element-plus/icons-vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { ObsSourceVo, OpsMetricLabelVo } from '@/api/moudels/ops'
import type { SettingsForm } from './useSettingsForm'
import {
    DEFAULT_OPS_VIRUS_PROC_FP,
    DEFAULT_OPS_VIRUS_LKM_FP,
    DEFAULT_OPS_VIRUS_FILE_PATTERN,
} from './useSettingsForm'
import ObsSourceDialog from '../components/ObsSourceDialog.vue'
import type { ObsSourceKind } from '../components/ObsSourceDialog.vue'
import { inspectHeaderAllowlist } from './headerAllowlist'
import { useOpsConfigStore } from '../stores/config'

const props = defineProps<{
    form: SettingsForm
    visible: boolean
    active: boolean
}>()

const emit = defineEmits<{
    (e: 'update:form', patch: Partial<SettingsForm>): void
}>()

const updateForm = <K extends keyof SettingsForm>(key: K, value: SettingsForm[K]) => {
    emit('update:form', { [key]: value } as Partial<SettingsForm>)
}

// ---- 指标来源 / 链路来源清单（设置 → 运维配置 → 采集，Phase 2 多源） ----
// 这两个源只服务于智能体工具与看板查询，不参与服务器采集（采集恒为 SSH 脚本）；
// 仅高级模式可配置，非高级只读。编码按 kind 唯一：指标来源与链路来源各自独立维护编码空间。
const $api = apiList as { ops: typeof opsApi }
const opsConfig = useOpsConfigStore()
const isAdvanced = computed(() => opsConfig.usageLevel === 'advanced')

/** 全部源清单（后端一次返回全部，前端按 kind 分两组渲染） */
const obsSources = ref<ObsSourceVo[]>([])
const sourcesLoading = ref(false)
/** 清单加载失败原因：区块内联展示（不依赖全局 toast） */
const sourcesError = ref('')
/** 各自的快速筛选（编码 / 名称 / 标签） */
const metricFilter = ref('')
const traceFilter = ref('')
const dialogOpen = ref(false)
const dialogKind = ref<ObsSourceKind>('metric')
/** 弹窗编辑目标；null = 新增 */
const dialogTarget = ref<ObsSourceVo | null>(null)

/** 每源就地的连通测试结果（按源 id 存，多源互不覆盖；'loading' = 测试中；undefined = 未测） */
const testState = ref<Record<number, { ok: boolean; message: string } | 'loading' | undefined>>({})
/** 每源就地的标签刷新结果（按源 id 存，多源不得互相覆盖；undefined = 尚未刷新） */
const tagsStateBySource = ref<Record<number, {
    state: 'loading' | 'ok' | 'empty' | 'error'
    refreshedAt: string
    labels: OpsMetricLabelVo[]
    error: string
} | undefined>>({})
/** 每源就地的「探测服务列表」结果（链路源；ops_trace_services 传 code，多源互不覆盖） */
const servicesStateBySource = ref<Record<number, {
    state: 'loading' | 'ok' | 'error'
    services: string[]
    supported: boolean
    elapsedMs: number
    error: string
} | undefined>>({})
/** 每源 ad-hoc 指标查询（ops_metric_query 传 code）：展开态 / 查询语句 / 执行中 / 结果 */
const sourceQueryOpen = ref<Record<number, boolean | undefined>>({})
const sourceQueryText = ref<Record<number, string | undefined>>({})
const sourceQueryRunning = ref<Record<number, boolean | undefined>>({})
const sourceQueryResult = ref<Record<number, { ok: boolean; text: string } | undefined>>({})
/** ad-hoc 查询默认语句：只取一条最通用的目标存活指标，避免误伤业务 */
const SOURCE_QUERY_DEFAULT = 'up'

// ---- 顶部页签（信息架构拆分）：记住上次停留，非法值回退第一个 ----
const OPS_SETTINGS_TAB_KEY = 'axiom.opsSettings.tab'
// 指标源 / 链路源已并入「采集」，不再是独立页签
const OPS_TABS = ['patrol', 'alert', 'heal', 'collect', 'security', 'board'] as const
type OpsSettingsTab = (typeof OPS_TABS)[number]
const DEFAULT_OPS_TAB: OpsSettingsTab = OPS_TABS[0]

/** 旧版独立页签的记忆值迁移到「采集」，避免升级后停在别的页签 */
const LEGACY_TAB_MAP: Record<string, OpsSettingsTab> = { metrics: 'collect', trace: 'collect' }

/** 读取上次停留页签；存储不可用或值非法时回退第一个 */
function readStoredTab(): OpsSettingsTab {
    try {
        const saved = localStorage.getItem(OPS_SETTINGS_TAB_KEY) ?? ''
        const name = LEGACY_TAB_MAP[saved] ?? saved
        return OPS_TABS.includes(name as OpsSettingsTab) ? (name as OpsSettingsTab) : DEFAULT_OPS_TAB
    } catch {
        return DEFAULT_OPS_TAB
    }
}

const activeTab = ref<OpsSettingsTab>(readStoredTab())
watch(activeTab, (name) => {
    try {
        localStorage.setItem(OPS_SETTINGS_TAB_KEY, name)
    } catch {
        /* 存储不可用仅本次不记忆，不影响配置本身 */
    }
})

/** 当前指标采集方式：恒为 SSH 脚本采集（外部指标源只服务智能体工具与看板查询，不参与采集） */
const metricSourceText = computed(() => 'SSH 脚本采集（完整采集脚本，含服务/容器/端口与访问探测）')

/** 看板 HTTP 请求头白名单的逐行校验结果：error 阻止保存，warn（重复头名）仅提示 */
const headerAllowlistIssues = computed(() => inspectHeaderAllowlist(props.form.widgetHttpHeaderAllowlist))
const headerAllowlistErrors = computed(() => headerAllowlistIssues.value.filter((issue) => issue.level === 'error'))
const headerAllowlistWarns = computed(() => headerAllowlistIssues.value.filter((issue) => issue.level === 'warn'))

/** 从 invokeCommand 抛出的错误取可展示原因（业务错误与原生错误都已带 message） */
function errorReason(err: unknown): string {
    const msg = err instanceof Error ? err.message : String(err ?? '')
    return msg.trim() || '未知错误'
}

/** 单源的展示形态 */
function apiTypeLabel(source: ObsSourceVo): string {
    if (source.kind === 'trace') return '标准 Jaeger HTTP API'
    return source.apiType === 'custom' ? '业务封装自定义端点' : 'Prometheus 原生'
}

/** 快速筛选：编码 / 名称 / 标签任一命中即保留 */
function matchFilter(source: ObsSourceVo, keyword: string): boolean {
    const q = keyword.trim().toLowerCase()
    if (!q) return true
    return (
        source.code.toLowerCase().includes(q) ||
        source.name.toLowerCase().includes(q) ||
        source.tags.some((t) => t.toLowerCase().includes(q))
    )
}

const metricSources = computed(() => obsSources.value.filter((s) => s.kind === 'metric' && matchFilter(s, metricFilter.value)))
const traceSources = computed(() => obsSources.value.filter((s) => s.kind === 'trace' && matchFilter(s, traceFilter.value)))
const metricTotal = computed(() => obsSources.value.filter((s) => s.kind === 'metric').length)
const traceTotal = computed(() => obsSources.value.filter((s) => s.kind === 'trace').length)

interface InlineTest {
    ok: boolean
    message: string
}
interface InlineTags {
    state: 'loading' | 'ok' | 'empty' | 'error'
    refreshedAt: string
    labels: OpsMetricLabelVo[]
    error: string
}
interface InlineServices {
    state: 'loading' | 'ok' | 'error'
    services: string[]
    supported: boolean
    elapsedMs: number
    error: string
}
/** 清单行：源 + 该源就地的测试 / 标签 / 服务列表状态（多源互不覆盖） */
interface SourceRow {
    source: ObsSourceVo
    /** 测试完成后的结果（测试中为 null，配合 testing 展示进度） */
    test: InlineTest | null
    testing: boolean
    tags: InlineTags | null
    tagsLoading: boolean
    services: InlineServices | null
    servicesLoading: boolean
}

function buildRows(list: ObsSourceVo[]): SourceRow[] {
    return list.map((source) => {
        const rawTest = testState.value[source.id] ?? null
        const tags = tagsStateBySource.value[source.id] ?? null
        const services = servicesStateBySource.value[source.id] ?? null
        return {
            source,
            test: rawTest && rawTest !== 'loading' ? rawTest : null,
            testing: rawTest === 'loading',
            tags,
            tagsLoading: tags?.state === 'loading',
            services: services && services.state !== 'loading' ? services : null,
            servicesLoading: services?.state === 'loading',
        }
    })
}

const metricRows = computed(() => buildRows(metricSources.value))
const traceRows = computed(() => buildRows(traceSources.value))

/** 清掉已删除源的就地结果（全部按源 id 存，避免残留串源） */
function pruneSourceState(ids: Set<number>) {
    const prune = (rec: Record<number, unknown>) => {
        for (const key of Object.keys(rec)) {
            if (!ids.has(Number(key))) delete rec[Number(key)]
        }
    }
    prune(testState.value)
    prune(tagsStateBySource.value)
    prune(servicesStateBySource.value)
    prune(sourceQueryOpen.value)
    prune(sourceQueryText.value)
    prune(sourceQueryRunning.value)
    prune(sourceQueryResult.value)
}

async function loadSources() {
    // 来源接口均要求高级等级（后端 require_advanced）：非高级不请求来源接口
    // （否则开页即弹「该功能仅高级使用等级可用」），仅展示只读提示。
    if (!isAdvanced.value) {
        obsSources.value = []
        sourcesError.value = ''
        return
    }
    try {
        sourcesLoading.value = true
        sourcesError.value = ''
        obsSources.value = await $api.ops.obsSourceList()
        // 清理已删除源的就地结果，避免残留（按 id 存，多源互不覆盖）
        pruneSourceState(new Set(obsSources.value.map((s) => s.id)))
    } catch (err) {
        // 全局提示仍由 invokeCommand 负责（不吞），这里补区块内联原因
        sourcesError.value = errorReason(err)
    } finally {
        sourcesLoading.value = false
    }
}

function openObsDialog(kind: ObsSourceKind, source: ObsSourceVo | null = null) {
    dialogKind.value = kind
    dialogTarget.value = source
    dialogOpen.value = true
}

/** 保存成功：刷新清单 + 清掉该源旧的就地结果 + 明确反馈 */
function onSourceSaved(saved: ObsSourceVo) {
    delete testState.value[saved.id]
    delete tagsStateBySource.value[saved.id]
    delete servicesStateBySource.value[saved.id]
    delete sourceQueryResult.value[saved.id]
    ElMessage.success(`已保存源「${saved.code}」`)
    void loadSources()
}

/** 已保存源的连通测试：结果就地展示（成功回延迟，失败回后端原因） */
async function testSource(source: ObsSourceVo) {
    testState.value = { ...testState.value, [source.id]: 'loading' }
    try {
        const r = await $api.ops.obsSourceTest(source.id)
        const scheme = r.ok && r.authScheme ? `（${r.authScheme}）` : ''
        testState.value = {
            ...testState.value,
            [source.id]: { ok: r.ok, message: r.ok ? `${r.message}${scheme}` : r.message },
        }
    } catch (err) {
        // 失败就地可见（全局提示在错误弹窗显示时会被抑制）
        testState.value = { ...testState.value, [source.id]: { ok: false, message: errorReason(err) } }
    }
}

/** 按源刷新指标标签（后端按 code 缓存，多源互不覆盖） */
async function refreshSourceTags(source: ObsSourceVo) {
    tagsStateBySource.value = {
        ...tagsStateBySource.value,
        [source.id]: { state: 'loading', refreshedAt: '', labels: [], error: '' },
    }
    try {
        const data = await $api.ops.metricTagsRefresh(source.code)
        const labels = data?.labels ?? []
        tagsStateBySource.value = {
            ...tagsStateBySource.value,
            [source.id]: {
                state: labels.length ? 'ok' : 'empty',
                refreshedAt: data?.refreshedAt ?? '',
                labels,
                error: '',
            },
        }
    } catch (err) {
        tagsStateBySource.value = {
            ...tagsStateBySource.value,
            [source.id]: { state: 'error', refreshedAt: '', labels: [], error: errorReason(err) },
        }
    }
}

/** 按源探测链路服务列表（ops_trace_services 传 code；结果按源就地展示，多源互不覆盖） */
async function probeServices(source: ObsSourceVo) {
    servicesStateBySource.value = {
        ...servicesStateBySource.value,
        [source.id]: { state: 'loading', services: [], supported: true, elapsedMs: 0, error: '' },
    }
    try {
        const data = await $api.ops.traceServices(source.code)
        servicesStateBySource.value = {
            ...servicesStateBySource.value,
            [source.id]: {
                state: 'ok',
                services: data?.services ?? [],
                supported: data?.supported !== false,
                elapsedMs: data?.elapsedMs ?? 0,
                error: '',
            },
        }
    } catch (err) {
        servicesStateBySource.value = {
            ...servicesStateBySource.value,
            [source.id]: { state: 'error', services: [], supported: true, elapsedMs: 0, error: errorReason(err) },
        }
    }
}

/** 展开 / 收起某源的 ad-hoc 指标查询（默认语句 up，首次展开时填充） */
function toggleSourceQuery(source: ObsSourceVo) {
    const open = !sourceQueryOpen.value[source.id]
    sourceQueryOpen.value = { ...sourceQueryOpen.value, [source.id]: open }
    if (open && !sourceQueryText.value[source.id]) {
        sourceQueryText.value = { ...sourceQueryText.value, [source.id]: SOURCE_QUERY_DEFAULT }
    }
}

/** 按源执行一次 ad-hoc 指标查询（ops_metric_query 传 code）：就地回条数与序列摘要 */
async function runSourceQuery(source: ObsSourceVo) {
    const query = (sourceQueryText.value[source.id] ?? '').trim() || SOURCE_QUERY_DEFAULT
    sourceQueryRunning.value = { ...sourceQueryRunning.value, [source.id]: true }
    sourceQueryResult.value = { ...sourceQueryResult.value, [source.id]: undefined }
    try {
        const series = await $api.ops.metricQuery(query, source.code, 5, 15, 10)
        const list = series ?? []
        const sample = list
            .slice(0, 3)
            .map((s) => s.labels.map(([k, v]) => `${k}=${v}`).join(','))
            .join(' | ')
        sourceQueryResult.value = {
            ...sourceQueryResult.value,
            [source.id]: {
                ok: true,
                text: list.length
                    ? `✓ 返回 ${list.length} 条序列${sample ? `：${sample}` : ''}`
                    : `✓ 查询成功，无匹配序列（${query}）`,
            },
        }
    } catch (err) {
        sourceQueryResult.value = {
            ...sourceQueryResult.value,
            [source.id]: { ok: false, text: `✕ 查询失败：${errorReason(err)}` },
        }
    } finally {
        sourceQueryRunning.value = { ...sourceQueryRunning.value, [source.id]: false }
    }
}

/** 删除源（二次确认）：智能体工具与看板后续无法再按该编码查询 */
async function removeSource(source: ObsSourceVo) {
    try {
        await ElMessageBox.confirm(
            `删除源「${source.code}」后，智能体工具与看板将无法再按该编码查询（数据库唯一索引同时释放）。`,
            '删除确认',
            { type: 'warning', confirmButtonText: '删除', cancelButtonText: '取消' },
        )
    } catch {
        return // 用户取消
    }
    try {
        await $api.ops.obsSourceDelete(source.id)
        ElMessage.success(`已删除源「${source.code}」`)
        void loadSources()
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

// 设置页在该面板可见且切到「运维配置」时才拉取来源清单（等级切换后即时重算）
watch(
    [() => props.active, () => props.visible, () => opsConfig.usageLevel],
    ([active, visible]) => {
        if (!active || !visible) return
        void opsConfig.ensureLoaded()
        void loadSources()
    },
    { immediate: true },
)

/** 无人值守告警分析处理的执行等级限制选项（配置值为允许自动执行的最高等级，超过才直接拒绝执行） */
/** 无人值守告警分析处理的执行等级限制选项（配置值为允许自动执行的最高等级，超过才直接拒绝执行）。
 * 服务器/数据库各一套：desc 分别与后端判定口径一致
 * （服务器 shell 命令 = ops_command_risk_judge 五级分级；数据库 SQL/Redis = db_sql_risk_judge 本地规则分级） */
/** 描述前缀：明确风险等级 > 当前项即直接拒绝执行 */
const rejectDesc = (label: string, desc: string) => `＞${label}直接拒绝；${desc}`
const SERVER_REJECT_LEVEL_OPTIONS = [
    { value: 'critical', label: '非常危险', desc: rejectDesc('非常危险', '不可逆破坏性操作：rm -rf 关键路径、mkfs、dd 写设备、fork 炸弹、关机等') },
    { value: 'high', label: '高', desc: rejectDesc('高', '重要变更：删除/清理数据、重启或停止服务、修改系统配置、批量操作') },
    { value: 'medium', label: '中', desc: rejectDesc('中', '有限变更：写应用层文件、重载配置、安装/更新包、创建清理临时文件') },
    { value: 'low', label: '低', desc: rejectDesc('低', '可回滚的轻微变更：创建普通文件、启动服务、读取并写日志') },
    { value: 'safe', label: '无风险', desc: rejectDesc('无风险', '纯只读：查询、诊断、状态采集') },
]
const DB_REJECT_LEVEL_OPTIONS = [
    { value: 'critical', label: '非常危险', desc: rejectDesc('非常危险', '不可恢复操作：DROP/TRUNCATE、INTO OUTFILE/LOAD_FILE、Redis FLUSHALL/SHUTDOWN/EVAL 等') },
    { value: 'high', label: '高', desc: rejectDesc('高', '重要变更：无 WHERE 的 UPDATE/DELETE（全表）、DDL 结构变更、Redis CLIENT KILL/ACL/集群变更') },
    { value: 'medium', label: '中', desc: rejectDesc('中', '有限变更：INSERT、带 WHERE 的 UPDATE/DELETE、Redis 写命令（SET/DEL 等）') },
    { value: 'low', label: '低', desc: rejectDesc('低', '轻微风险只读：无 LIMIT 的 SELECT（可能全表扫描）、Redis KEYS 全键扫描') },
    { value: 'safe', label: '无风险', desc: rejectDesc('无风险', '纯只读：含 LIMIT 的 SELECT、SHOW/DESC/EXPLAIN、Redis 只读命令（GET/INFO 等）') },
]
</script>

<template>
    <el-tabs v-model="activeTab" tab-position="top" class="ops-settings-tabs">
        <el-tab-pane label="巡检" name="patrol">
            <section class="section-block">
                <div class="section-title">巡检配置</div>
                <p class="section-desc">按周期自动巡检服务器：提前发现隐患、异常主动上报，无需人工盯盘。</p>
                <div class="section-grid">
                    <el-form-item>
                        <template #label>
                            <span>巡检超时时间（分钟）</span>
                            <el-tooltip content="单次巡检任务的最大执行时间，超过后自动终止，默认 30 分钟。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsInspectionTimeoutMin"
                            :min="1"
                            :step="5"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsInspectionTimeoutMin', value)"
                        />
                    </el-form-item>
                </div>
            </section>
        </el-tab-pane>
        <el-tab-pane label="告警" name="alert">
            <section class="section-block">
                <div class="section-title">告警配置</div>
                <p class="section-desc">指标越线或异常波动自动告警，并按防抖窗口限流自动排查；告警后的自动修复与等级限制在「自愈」页签配置。</p>
                <div class="section-grid">
                    <el-form-item>
                        <template #label>
                            <span>CPU 告警阈值（%）</span>
                            <el-tooltip content="CPU 单次采样达到该百分比时触发 critical 告警，默认 90%。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsAlertCpuThreshold"
                            :min="0"
                            :max="100"
                            :step="1"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsAlertCpuThreshold', value)"
                        />
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>内存告警阈值（%）</span>
                            <el-tooltip content="内存单次采样达到该百分比时触发 critical 告警，默认 85%。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsAlertMemoryThreshold"
                            :min="0"
                            :max="100"
                            :step="1"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsAlertMemoryThreshold', value)"
                        />
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>磁盘告警阈值（%）</span>
                            <el-tooltip content="磁盘根分区采样达到该百分比时触发 warning 告警，默认 85%。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsAlertDiskThreshold"
                            :min="0"
                            :max="100"
                            :step="1"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsAlertDiskThreshold', value)"
                        />
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>连接数占比告警阈值（%）</span>
                            <el-tooltip content="实际 TCP 连接数占服务器配置的最大连接数（ulimit -n）比例达到该百分比时触发 warning 告警；最大连接数不可用时不判定，默认 85%。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsAlertConnThreshold"
                            :min="0"
                            :max="100"
                            :step="1"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsAlertConnThreshold', value)"
                        />
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>线程数占比告警阈值（%）</span>
                            <el-tooltip content="系统线程总数（/proc 下全部进程线程计数）占内核线程上限（threads-max）比例达到该百分比时触发 warning 告警；内核线程上限不可用时不判定，默认 85%。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsAlertThreadThreshold"
                            :min="0"
                            :max="100"
                            :step="1"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsAlertThreadThreshold', value)"
                        />
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>带宽占比告警阈值（%）</span>
                            <el-tooltip content="网络下载/上传速率占服务器最大带宽（up 状态物理网卡速率之和）比例达到该百分比时触发 warning 告警；最大带宽不可用时不判定，默认 85%。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsAlertBandwidthThreshold"
                            :min="0"
                            :max="100"
                            :step="1"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsAlertBandwidthThreshold', value)"
                        />
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>速率突增告警百分比（%）</span>
                            <el-tooltip content="网络下载/上传、磁盘读/写速率相对近期基线（最近 10 次采样均值，样本不足 3 次不判定）上涨超过该百分比时触发 warning 告警，默认 300%。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsAlertSpikePercent"
                            :min="10"
                            :max="10000"
                            :step="50"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsAlertSpikePercent', value)"
                        />
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>网络速率突增下限（KB/s）</span>
                            <el-tooltip content="网络速率低于该值时不参与突增判定，避免低流量下的百分比误报，默认 1024 KB/s。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsAlertNetSpikeFloorKbps"
                            :min="0"
                            :step="256"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsAlertNetSpikeFloorKbps', value)"
                        />
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>磁盘 IO 速率突增下限（KB/s）</span>
                            <el-tooltip content="磁盘读/写速率低于该值时不参与突增判定，避免低负载下的百分比误报，默认 5120 KB/s。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsAlertDiskSpikeFloorKbps"
                            :min="0"
                            :step="1024"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsAlertDiskSpikeFloorKbps', value)"
                        />
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>主机失联判定失败次数</span>
                            <el-tooltip content="连续采样失败达到该次数时判定主机失联（critical），默认 3 次。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsAlertOfflineFailCount"
                            :min="1"
                            :step="1"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsAlertOfflineFailCount', value)"
                        />
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>告警排查防抖窗口（分钟）</span>
                            <el-tooltip content="告警自动排查的防抖窗口时间（分钟），同一主机在同一告警类型（如 CPU、内存、磁盘）的窗口内仅触发一次排查，默认 120（2 小时）。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsAnalyzeDebounceMin"
                            :min="1"
                            :step="5"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsAnalyzeDebounceMin', value)"
                        />
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>告警排查并发上限</span>
                            <el-tooltip content="告警自动排查的最大并发数，范围 1-50，默认 2。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsAnalyzeConcurrency"
                            :min="1"
                            :max="50"
                            :step="1"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsAnalyzeConcurrency', value)"
                        />
                    </el-form-item>
                </div>
            </section>
        </el-tab-pane>
        <el-tab-pane label="自愈" name="heal">
            <section class="section-block">
                <div class="section-title">自愈配置</div>
                <p class="section-desc">让智能体在告警后自己动手：按提示词划定的范围自动修复常见故障，高风险动作按等级拦下。</p>
                <div class="section-grid">
                    <el-form-item class="span-2 compact-switch">
                        <template #label>
                            <span>开启服务器告警分析 LLM 自动修复</span>
                            <el-tooltip content="开启后，服务器告警分析处理智能体在分析未处理告警的同时，按下方说明的场景范围自动执行修复动作；关闭则仅分析原因并输出报告。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-switch
                            :model-value="props.form.opsAlertAutoHandle"
                            @update:model-value="(value) => updateForm('opsAlertAutoHandle', Boolean(value))"
                        />
                        <span class="inline-hint">开启后自动分析并修复未处理告警；关闭则仅分析不处理</span>
                    </el-form-item>
                    <el-form-item class="span-2">
                        <template #label>
                            <span>自动修复提示词</span>
                            <el-tooltip content="这段文字会作为提示词交给服务器告警分析智能体，划定它可以自行修复的场景；范围外的问题只分析原因、给出建议。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input
                            type="textarea"
                            :rows="7"
                            :model-value="props.form.opsAlertAutoFixScope"
                            :disabled="!props.form.opsAlertAutoHandle"
                            @update:model-value="(value: string) => updateForm('opsAlertAutoFixScope', value)"
                        />
                        <div class="hint">仅在「开启服务器告警分析 LLM 自动修复」时生效</div>
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>自动修复服务器执行等级限制</span>
                            <el-tooltip placement="top" popper-class="ops-reject-level-tip">
                                <template #content>
                                    <div>开启「服务器告警分析 LLM 自动修复」时生效。</div>
                                    <div>该值为告警自动处理流程（无人值守）中允许自动执行的最高风险等级，等级含义见下拉选项说明。</div>
                                    <div>超过该等级的脚本直接拒绝执行、记录 blocked 审计，并由智能体在结论中给出手动处理建议。</div>
                                    <div>默认「高」，即仅非常危险（不可逆破坏性操作）被拒绝；选「非常危险」表示不做限制、全部允许自动执行；选「无风险」表示仅只读操作可执行。</div>
                                </template>
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-select
                            :model-value="props.form.opsAlertFixRejectLevel"
                            :disabled="!props.form.opsAlertAutoHandle"
                            popper-class="ops-reject-level-popper"
                            style="width: 100%"
                            @update:model-value="(value: string) => updateForm('opsAlertFixRejectLevel', value)"
                        >
                            <el-option
                                v-for="opt in SERVER_REJECT_LEVEL_OPTIONS"
                                :key="opt.value"
                                :label="opt.label"
                                :value="opt.value"
                            >
                                <div class="reject-level-option">
                                    <span>{{ opt.label }}</span>
                                    <span class="reject-level-desc">{{ opt.desc }}</span>
                                </div>
                            </el-option>
                        </el-select>
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>仅分析服务器执行等级限制</span>
                            <el-tooltip placement="top" popper-class="ops-reject-level-tip">
                                <template #content>
                                    <div>关闭「服务器告警分析 LLM 自动修复」（仅分析不处理）时生效。</div>
                                    <div>该值为告警自动分析流程（无人值守）中允许自动执行的最高风险等级，等级含义见下拉选项说明。</div>
                                    <div>超过该等级的脚本直接拒绝执行、记录 blocked 审计，并由智能体在结论中给出手动处理建议。</div>
                                    <div>默认「中」，即高危及以上被拒绝；选「非常危险」表示不做限制；选「无风险」表示仅只读操作可执行。</div>
                                </template>
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-select
                            :model-value="props.form.opsAlertAnalyzeRejectLevel"
                            :disabled="props.form.opsAlertAutoHandle"
                            popper-class="ops-reject-level-popper"
                            style="width: 100%"
                            @update:model-value="(value: string) => updateForm('opsAlertAnalyzeRejectLevel', value)"
                        >
                            <el-option
                                v-for="opt in SERVER_REJECT_LEVEL_OPTIONS"
                                :key="opt.value"
                                :label="opt.label"
                                :value="opt.value"
                            >
                                <div class="reject-level-option">
                                    <span>{{ opt.label }}</span>
                                    <span class="reject-level-desc">{{ opt.desc }}</span>
                                </div>
                            </el-option>
                        </el-select>
                    </el-form-item>
                    <el-form-item class="span-2 compact-switch">
                        <template #label>
                            <span>开启数据库自动修复</span>
                            <el-tooltip content="开启后，数据源告警分析处理智能体在分析未处理告警的同时，按下方说明的场景范围自动执行修复动作（如 killSession、低危清理 SQL）；关闭则仅分析原因并给出建议，默认关闭。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-switch
                            :model-value="props.form.opsDbAutoHandle"
                            @update:model-value="(value) => updateForm('opsDbAutoHandle', Boolean(value))"
                        />
                        <span class="inline-hint">开启后自动分析并修复数据源告警；关闭则仅分析不处理</span>
                    </el-form-item>
                    <el-form-item class="span-2">
                        <template #label>
                            <span>自动修复提示词</span>
                            <el-tooltip content="这段文字会作为提示词交给数据库告警分析智能体，划定它可以自行修复的场景；范围外的问题只分析原因、给出建议。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input
                            type="textarea"
                            :rows="5"
                            :model-value="props.form.opsDbAutoFixScope"
                            :disabled="!props.form.opsDbAutoHandle"
                            @update:model-value="(value: string) => updateForm('opsDbAutoFixScope', value)"
                        />
                        <div class="hint">仅在「开启数据库自动修复」时生效；留空保存后恢复内置默认场景</div>
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>自动修复数据库执行等级限制</span>
                            <el-tooltip placement="top" popper-class="ops-reject-level-tip">
                                <template #content>
                                    <div>开启「数据库自动修复」时生效。</div>
                                    <div>该值为数据源告警自动处理流程（无人值守）中允许自动执行的最高风险等级，等级含义见下拉选项说明。</div>
                                    <div>超过该等级的 SQL/Redis 命令直接拒绝执行、记录 blocked 审计，并由智能体在结论中给出手动处理建议。</div>
                                    <div>默认「高」，即仅非常危险（DROP/TRUNCATE/FLUSHALL 等）被拒绝；选「非常危险」表示不做限制、全部允许自动执行；选「无风险」表示仅只读查询可执行。</div>
                                </template>
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-select
                            :model-value="props.form.opsDbFixRejectLevel"
                            :disabled="!props.form.opsDbAutoHandle"
                            popper-class="ops-reject-level-popper"
                            style="width: 100%"
                            @update:model-value="(value: string) => updateForm('opsDbFixRejectLevel', value)"
                        >
                            <el-option
                                v-for="opt in DB_REJECT_LEVEL_OPTIONS"
                                :key="opt.value"
                                :label="opt.label"
                                :value="opt.value"
                            >
                                <div class="reject-level-option">
                                    <span>{{ opt.label }}</span>
                                    <span class="reject-level-desc">{{ opt.desc }}</span>
                                </div>
                            </el-option>
                        </el-select>
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>仅分析数据库执行等级限制</span>
                            <el-tooltip placement="top" popper-class="ops-reject-level-tip">
                                <template #content>
                                    <div>关闭「数据库自动修复」（仅分析不处理）时生效。</div>
                                    <div>该值为数据源告警自动分析流程（无人值守）中允许自动执行的最高风险等级，等级含义见下拉选项说明。</div>
                                    <div>超过该等级的 SQL/Redis 命令直接拒绝执行、记录 blocked 审计，并由智能体在结论中给出手动处理建议。</div>
                                    <div>默认「中」，即高危及以上被拒绝；选「非常危险」表示不做限制；选「无风险」表示仅只读查询可执行。</div>
                                </template>
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-select
                            :model-value="props.form.opsDbAnalyzeRejectLevel"
                            :disabled="props.form.opsDbAutoHandle"
                            popper-class="ops-reject-level-popper"
                            style="width: 100%"
                            @update:model-value="(value: string) => updateForm('opsDbAnalyzeRejectLevel', value)"
                        >
                            <el-option
                                v-for="opt in DB_REJECT_LEVEL_OPTIONS"
                                :key="opt.value"
                                :label="opt.label"
                                :value="opt.value"
                            >
                                <div class="reject-level-option">
                                    <span>{{ opt.label }}</span>
                                    <span class="reject-level-desc">{{ opt.desc }}</span>
                                </div>
                            </el-option>
                        </el-select>
                    </el-form-item>
                </div>
            </section>
        </el-tab-pane>
        <el-tab-pane label="采集" name="collect">
            <section class="section-block">
                <div class="section-title">采集配置</div>
                <p class="section-desc">决定采集节奏与数据留存：多久采一次、要不要探测服务、明细与预测留多久。</p>
                <div class="section-grid">
                    <el-form-item>
                        <template #label>
                            <span>指标采集间隔（秒）</span>
                            <el-tooltip content="运维指标采集的间隔时间（秒），范围 10-3600，默认 60。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsCollectIntervalSec"
                            :min="10"
                            :max="3600"
                            :step="10"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsCollectIntervalSec', value)"
                        />
                    </el-form-item>
                    <el-form-item class="compact-switch">
                        <template #label>
                            <span>开启服务访问探测</span>
                            <el-tooltip content="在「服务器管理」里给服务/容器填过「探测地址」（一般是它的健康检查页地址）后，采集时会顺带访问这个地址：连不上、超时或返回 5xx 就告警，恢复正常后自动消除。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-switch
                            :model-value="props.form.opsUrlProbeEnabled"
                            @update:model-value="(value) => updateForm('opsUrlProbeEnabled', Boolean(value))"
                        />
                        <span class="inline-hint">定期访问服务/容器上登记的探测地址，通了就正常、不通就告警</span>
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>访问探测超时时间（秒）</span>
                            <el-tooltip content="访问探测多久没响应就算失败（秒），范围 1-60，默认 5。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsUrlProbeTimeoutSec"
                            :min="1"
                            :max="60"
                            :step="1"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsUrlProbeTimeoutSec', value)"
                        />
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>指标明细保留时长（小时）</span>
                            <el-tooltip content="服务器指标明细数据的保留时长（小时），超过后自动清理，默认 24。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsMetricRetentionHours"
                            :min="1"
                            :step="1"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsMetricRetentionHours', value)"
                        />
                    </el-form-item>
                    <el-form-item>
                        <template #label>
                            <span>预测结果保留天数</span>
                            <el-tooltip content="预测结果数据的保留天数，超过后自动清理，默认 90。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input-number
                            :model-value="props.form.opsPredictionRetentionDays"
                            :min="1"
                            :step="1"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('opsPredictionRetentionDays', value)"
                        />
                    </el-form-item>
                </div>
            </section>
            <section class="section-block">
                <div class="section-subtitle">指标来源</div>
                <p class="section-desc">服务器指标采集恒为 SSH 脚本（完整采集脚本，含服务/容器/端口与访问探测）；此处配置的外部指标源仅用于智能体工具与看板查询，不参与服务器采集。</p>
                <div class="section-grid">
                    <el-form-item class="span-2">
                        <template #label>
                            <span>当前采集方式</span>
                            <el-tooltip
                                content="服务器指标采集恒为 SSH 脚本采集（运行完整采集脚本，服务/容器/访问探测不可替代），不受外部指标源影响；外部指标源仅用于智能体工具与看板查询。"
                                placement="top"
                            >
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <div class="source-row">
                            <el-tag type="info" size="small" effect="plain">
                                SSH 采集
                            </el-tag>
                            <span class="ops-mono source-value">{{ metricSourceText }}</span>
                        </div>
                        <div v-if="!isAdvanced" class="hint">采集方式对所有等级均为 SSH 脚本；升级到高级模式可配置供智能体工具与看板查询的外部指标源。</div>
                    </el-form-item>
                </div>
                <!-- 源清单（多源）：编码按类型唯一，工具 / 看板按编码选用 -->
                <div class="source-toolbar">
                    <el-input
                        v-model="metricFilter"
                        class="source-filter"
                        size="small"
                        clearable
                        placeholder="筛选编码 / 名称 / 标签"
                    />
                    <span class="source-count">{{ metricTotal }} 个源</span>
                    <span class="toolbar-spacer"></span>
                    <button v-if="isAdvanced" type="button" class="ops-btn-ghost source-btn" @click="openObsDialog('metric')">
                        + 新增源
                    </button>
                </div>
                <!-- 非高级：只读（与「采集」页签其它高级项一致的提示风格） -->
                <div v-if="!isAdvanced" class="hint">非高级使用等级：来源清单只读。升级到高级后可新增 / 编辑 / 删除 / 连通测试，并按源刷新标签。</div>
                <div v-else-if="sourcesLoading && !obsSources.length" class="hint">正在加载来源清单…</div>
                <div v-else-if="sourcesError" class="hint hint-error">
                    加载失败：{{ sourcesError }}
                    <button type="button" class="ops-btn-ghost source-btn" @click="loadSources">重试</button>
                </div>
                <div v-else-if="!metricSources.length" class="hint">
                    <template v-if="metricFilter.trim()">没有匹配「{{ metricFilter.trim() }}」的指标源：换个编码 / 名称 / 标签试试。</template>
                    <template v-else>还没有指标源：点「+ 新增源」填唯一编码与 API 地址，保存后智能体工具与看板即可按编码查询（开发 / 测试 / 正式可各配一个）。</template>
                </div>
                <div v-else class="source-list">
                    <div v-for="row in metricRows" :key="row.source.id" class="source-item">
                        <div class="source-head">
                            <span class="ops-mono tag source-code">{{ row.source.code }}</span>
                            <span class="source-name">{{ row.source.name || '未命名' }}</span>
                            <span v-for="t in row.source.tags" :key="t" class="ops-mono tag">{{ t }}</span>
                            <span class="ops-mono source-shape">{{ apiTypeLabel(row.source) }}</span>
                            <el-tag :type="row.source.hasToken ? 'success' : 'info'" size="small" effect="plain">
                                {{ row.source.hasToken ? '鉴权已配置' : '无鉴权' }}
                            </el-tag>
                        </div>
                        <div class="source-meta">
                            <span class="ops-mono source-value">{{ row.source.baseUrl || '未填地址' }}</span>
                            <span v-if="row.source.remark" class="source-remark">{{ row.source.remark }}</span>
                            <span v-if="row.source.updatedAt" class="source-updated">更新于 {{ row.source.updatedAt }}</span>
                        </div>
                        <div class="source-row source-actions">
                            <button type="button" class="ops-btn-ghost source-btn" @click="openObsDialog('metric', row.source)">编辑</button>
                            <button type="button" class="ops-btn-ghost source-btn" :disabled="row.testing" @click="testSource(row.source)">
                                {{ row.testing ? '测试中…' : '连通测试' }}
                            </button>
                            <button type="button" class="ops-btn-ghost source-btn" :disabled="row.tagsLoading" @click="refreshSourceTags(row.source)">
                                {{ row.tagsLoading ? '刷新中…' : '刷新标签' }}
                            </button>
                            <button type="button" class="ops-btn-ghost source-btn" @click="toggleSourceQuery(row.source)">
                                {{ sourceQueryOpen[row.source.id] ? '收起查询' : '按源查询' }}
                            </button>
                            <button type="button" class="ops-btn-ghost source-btn source-btn--danger" @click="removeSource(row.source)">删除</button>
                        </div>
                        <!-- 按源 ad-hoc 查询（ops_metric_query 带 code）：验证该源上某条 PromQL 能不能出数 -->
                        <div v-if="sourceQueryOpen[row.source.id]" class="source-query">
                            <el-input
                                v-model="sourceQueryText[row.source.id]"
                                class="source-query-input"
                                size="small"
                                :placeholder="`PromQL，默认 ${SOURCE_QUERY_DEFAULT}`"
                                @keyup.enter="runSourceQuery(row.source)"
                            />
                            <button
                                type="button"
                                class="ops-btn-ghost source-btn"
                                :disabled="sourceQueryRunning[row.source.id]"
                                @click="runSourceQuery(row.source)"
                            >
                                {{ sourceQueryRunning[row.source.id] ? '查询中…' : '查询' }}
                            </button>
                            <span class="source-query-tip">按编码「{{ row.source.code }}」查询该源</span>
                        </div>
                        <div
                            v-if="sourceQueryResult[row.source.id]"
                            class="source-result"
                            :class="sourceQueryResult[row.source.id]?.ok ? 'source-result--ok' : 'source-result--error'"
                        >
                            {{ sourceQueryResult[row.source.id]?.text }}
                        </div>
                        <!-- 连通测试失败：就地展示后端原因（全局提示在错误弹窗显示时会被抑制） -->
                        <div v-if="row.test" class="source-result" :class="row.test.ok ? 'source-result--ok' : 'source-result--error'">
                            {{ row.test.ok ? '✓' : '✕' }} {{ row.test.message }}
                        </div>
                        <!-- 标签发现结果按源就地展示（多源互不覆盖） -->
                        <div v-if="row.tags" class="source-tags">
                            <template v-if="row.tags.state === 'loading'">正在刷新标签…</template>
                            <template v-else-if="row.tags.state === 'error'">
                                <span class="hint-error">✕ 刷新失败：{{ row.tags.error }}</span>
                            </template>
                            <template v-else>
                                <div class="source-tags-head">
                                    {{ row.tags.state === 'ok' ? `共 ${row.tags.labels.length} 个标签` : '未发现标签' }}
                                    <span v-if="row.tags.refreshedAt"> · 刷新于 {{ row.tags.refreshedAt }}</span>
                                </div>
                                <div v-if="row.tags.labels.length" class="tag-list">
                                    <div v-for="tag in row.tags.labels" :key="tag.name" class="tag-item">
                                        <span class="ops-mono tag-name">{{ tag.name }}</span>
                                        <span class="tag-values">
                                            <span class="tag-count">取值 {{ tag.values.length }} 个：</span>
                                            <span class="tag-value-list">{{ tag.values.join('、') || '—' }}</span>
                                        </span>
                                    </div>
                                </div>
                            </template>
                        </div>
                    </div>
                </div>
            </section>
            <section v-if="isAdvanced" class="section-block">
                <div class="section-subtitle">链路来源</div>
                <p class="section-desc">链路源仅用于智能体工具与看板查询（按 TraceID 或条件检索链路），不参与服务器采集；接入后可追踪一次请求在各服务间的耗时，定位慢在哪一跳。可按开发 / 测试 / 正式配置多个源，各用唯一编码区分（与指标源各自独立，编码可同名）。</p>
                <!-- 源清单（多源）：与指标来源同款交互（编辑 / 连通测试 / 删除） -->
                <div class="source-toolbar">
                    <el-input
                        v-model="traceFilter"
                        class="source-filter"
                        size="small"
                        clearable
                        placeholder="筛选编码 / 名称 / 标签"
                    />
                    <span class="source-count">{{ traceTotal }} 个源</span>
                    <span class="toolbar-spacer"></span>
                    <button v-if="isAdvanced" type="button" class="ops-btn-ghost source-btn" @click="openObsDialog('trace')">
                        + 新增源
                    </button>
                </div>
                <div v-if="sourcesLoading && !obsSources.length" class="hint">正在加载来源清单…</div>
                <div v-else-if="sourcesError" class="hint hint-error">
                    加载失败：{{ sourcesError }}
                    <button type="button" class="ops-btn-ghost source-btn" @click="loadSources">重试</button>
                </div>
                <div v-else-if="!traceSources.length" class="hint">
                    <template v-if="traceFilter.trim()">没有匹配「{{ traceFilter.trim() }}」的链路源：换个编码 / 名称 / 标签试试。</template>
                    <template v-else>还没有链路源：点「+ 新增源」填唯一编码与 Jaeger Query 地址，保存后智能体工具与看板即可按编码检索链路。</template>
                </div>
                <div v-else class="source-list">
                    <div v-for="row in traceRows" :key="row.source.id" class="source-item">
                        <div class="source-head">
                            <span class="ops-mono tag source-code">{{ row.source.code }}</span>
                            <span class="source-name">{{ row.source.name || '未命名' }}</span>
                            <span v-for="t in row.source.tags" :key="t" class="ops-mono tag">{{ t }}</span>
                            <span class="ops-mono source-shape">{{ apiTypeLabel(row.source) }}</span>
                            <el-tag :type="row.source.hasToken ? 'success' : 'info'" size="small" effect="plain">
                                {{ row.source.hasToken ? '鉴权已配置' : '无鉴权' }}
                            </el-tag>
                        </div>
                        <div class="source-meta">
                            <span class="ops-mono source-value">{{ row.source.baseUrl || '未填地址' }}</span>
                            <span v-if="row.source.remark" class="source-remark">{{ row.source.remark }}</span>
                            <span v-if="row.source.updatedAt" class="source-updated">更新于 {{ row.source.updatedAt }}</span>
                        </div>
                        <div class="source-row source-actions">
                            <button type="button" class="ops-btn-ghost source-btn" @click="openObsDialog('trace', row.source)">编辑</button>
                            <button type="button" class="ops-btn-ghost source-btn" :disabled="row.testing" @click="testSource(row.source)">
                                {{ row.testing ? '测试中…' : '连通测试' }}
                            </button>
                            <button type="button" class="ops-btn-ghost source-btn" :disabled="row.servicesLoading" @click="probeServices(row.source)">
                                {{ row.servicesLoading ? '探测中…' : '探测服务' }}
                            </button>
                            <button type="button" class="ops-btn-ghost source-btn source-btn--danger" @click="removeSource(row.source)">删除</button>
                        </div>
                        <div v-if="row.test" class="source-result" :class="row.test.ok ? 'source-result--ok' : 'source-result--error'">
                            {{ row.test.ok ? '✓' : '✕' }} {{ row.test.message }}
                        </div>
                        <!-- 服务列表探测按源就地展示（ops_trace_services 带 code，多源互不覆盖） -->
                        <div v-if="row.services" class="source-tags">
                            <template v-if="row.services.state === 'error'">
                                <span class="hint-error">✕ 探测失败：{{ row.services.error }}</span>
                            </template>
                            <template v-else>
                                <div class="source-tags-head">
                                    <template v-if="!row.services.supported">该链路源不支持服务列表查询</template>
                                    <template v-else-if="row.services.services.length">
                                        共 {{ row.services.services.length }} 个服务<span v-if="row.services.elapsedMs"> · 耗时 {{ row.services.elapsedMs }}ms</span>
                                    </template>
                                    <template v-else>未发现服务</template>
                                </div>
                                <div v-if="row.services.services.length" class="tag-list">
                                    <span v-for="name in row.services.services" :key="name" class="ops-mono tag">{{ name }}</span>
                                </div>
                            </template>
                        </div>
                    </div>
                </div>
            </section>
        </el-tab-pane>
        <el-tab-pane label="安全" name="security">
            <section class="section-block">
                <div class="section-title">安全配置</div>
                <p class="section-desc">统一管理危险扫描的识别特征与数据库控制台的安全策略。</p>
            </section>
            <section class="section-block">
                <div class="section-subtitle">病毒特征库（危险扫描）</div>
                <p class="section-desc">配置危险扫描的识别特征：可疑进程、内核模块与文件命名，扫描命中即记为隐患。</p>
                <div class="section-grid">
                    <el-form-item class="span-2">
                        <template #label>
                            <span>恶意进程名指纹</span>
                            <el-tooltip
                                content="危险扫描「命中已知恶意程序进程指纹」规则使用的名单，grep -E 正则语法，用 | 分隔多个特征；作用于进程名与启动参数。"
                                placement="top"
                            >
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input
                            type="textarea"
                            :rows="3"
                            :model-value="props.form.opsVirusProcFp"
                            :placeholder="DEFAULT_OPS_VIRUS_PROC_FP"
                            @update:model-value="(value: string) => updateForm('opsVirusProcFp', value)"
                        />
                        <div class="hint">留空保存后恢复内置默认名单</div>
                    </el-form-item>
                    <el-form-item class="span-2">
                        <template #label>
                            <span>恶意内核模块指纹</span>
                            <el-tooltip
                                content="危险扫描「命中已知恶意内核模块指纹」规则使用的名单，grep -E 正则语法，用 | 分隔多个特征；作用于已加载内核模块（lsmod）名称。"
                                placement="top"
                            >
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input
                            type="textarea"
                            :rows="3"
                            :model-value="props.form.opsVirusLkmFp"
                            :placeholder="DEFAULT_OPS_VIRUS_LKM_FP"
                            @update:model-value="(value: string) => updateForm('opsVirusLkmFp', value)"
                        />
                        <div class="hint">留空保存后恢复内置默认名单</div>
                    </el-form-item>
                    <el-form-item class="span-2">
                        <template #label>
                            <span>恶意文件命名特征</span>
                            <el-tooltip
                                content="危险扫描「用户可写目录近 14 天新增可疑可执行文件」重规则（默认禁用）使用的名单，grep -E 正则语法，用 | 分隔多个特征；作用于文件全路径。"
                                placement="top"
                            >
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input
                            type="textarea"
                            :rows="3"
                            :model-value="props.form.opsVirusFilePattern"
                            :placeholder="DEFAULT_OPS_VIRUS_FILE_PATTERN"
                            @update:model-value="(value: string) => updateForm('opsVirusFilePattern', value)"
                        />
                        <div class="hint">留空保存后恢复内置默认名单；修改对下一次扫描生效</div>
                    </el-form-item>
                </div>
            </section>
            <section class="section-block">
                <div class="section-subtitle">SQL 控制台</div>
                <p class="section-desc">控制台手写 SQL 的安全策略：开启只读模式后，非 SELECT 语句一律需人工确认。</p>
                <div class="section-grid">
                    <el-form-item class="span-2 compact-switch">
                        <template #label>
                            <span>开启 SQL 控制台只读模式</span>
                            <el-tooltip content="开启后，在 SQL 控制台手动执行的非 SELECT 语句一律需要人工确认；仅作用于 SQL 控制台手动执行，不影响 LLM 工具的确认判定（由工具权限与确认等级控制），默认开启。" placement="top">
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-switch
                            :model-value="props.form.opsDbReadOnlyEnabled"
                            @update:model-value="(value) => updateForm('opsDbReadOnlyEnabled', Boolean(value))"
                        />
                        <span class="inline-hint">开启后控制台手写 SQL 的写操作需人工确认；关闭则按确认等级阈值判定</span>
                    </el-form-item>
                </div>
            </section>
        </el-tab-pane>
        <el-tab-pane label="看板" name="board">
            <section class="section-block">
                <div class="section-title">看板配置</div>
                <p class="section-desc">控制看板能访问哪些外部接口：不在白名单内的请求一律拒绝，内网地址可单独放开或收紧。</p>
                <div class="section-grid">
                    <el-form-item class="span-2">
                        <template #label>
                            <span>域名白名单</span>
                            <el-tooltip
                                content="看板通过 window.axiom.getData('http', …) 拉取外部接口数据时，仅允许访问此白名单内的域名。每行一条：裸 host（如 prom.example.com，不限协议端口）或 scheme://host[:port]（精确匹配）。留空表示全部拒绝。内网地址由下方「允许访问内网地址」控制（默认允许）。"
                                placement="top"
                            >
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input
                            type="textarea"
                            :rows="4"
                            :model-value="props.form.widgetHttpAllowlist"
                            placeholder="例如：&#10;prom.example.com&#10;https://api.internal.io:8443"
                            @update:model-value="(value: string) => updateForm('widgetHttpAllowlist', value)"
                        />
                        <div class="hint">保存后即时生效；不在白名单的请求会被拒绝并在看板显示占位提示</div>
                    </el-form-item>
                    <el-form-item class="span-2">
                        <template #label>
                            <span>请求头白名单</span>
                            <el-tooltip
                                content="看板通过 window.axiom.getData('http', …) 取数时允许透传的请求头名（每行一个，大小写不敏感），用于透传业务网关自己的作用域/租户头。authorization / content-type / accept 三个内置头始终放行，下面的名单是在此之外**追加**放行；留空 = 只有内置三头。未放行的请求头会被后端明确拒绝并报错（不再静默丢弃），看板把该错误显示给用户即可。"
                                placement="top"
                            >
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-input
                            type="textarea"
                            :rows="4"
                            :model-value="props.form.widgetHttpHeaderAllowlist"
                            placeholder="例如：&#10;x-vendor-project&#10;x-tenant-id"
                            @update:model-value="(value: string) => updateForm('widgetHttpHeaderAllowlist', value)"
                        />
                        <div v-for="issue in headerAllowlistErrors" :key="`e${issue.line}`" class="hint-error">
                            ✕ 第 {{ issue.line }} 行「{{ issue.text }}」：{{ issue.reason }}
                        </div>
                        <div v-for="issue in headerAllowlistWarns" :key="`w${issue.line}`" class="hint">
                            ！第 {{ issue.line }} 行「{{ issue.text }}」：{{ issue.reason }}
                        </div>
                        <div class="hint">
                            在内置放行 authorization / content-type / accept 之外，追加放行下列请求头名；留空 = 只有内置三头。头名须为 RFC 7230 token（不含冒号、空格、换行），空行与 # 开头的注释行忽略，存在非法行时保存会被拦下
                        </div>
                    </el-form-item>
                    <el-form-item class="span-2">
                        <template #label>
                            <span>允许访问内网地址</span>
                            <el-tooltip
                                content="看板拉取的数据接口部署在内网（域名解析到 10.x、192.168.x 等保留地址）时的处理：默认允许，白名单内目标直接放行；关闭后恢复严格防护，解析到内网/保留地址一律拒绝。仅对白名单内目标生效。"
                                placement="top"
                            >
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <el-switch
                            :model-value="props.form.widgetHttpAllowIntranet"
                            @update:model-value="(value: boolean) => updateForm('widgetHttpAllowIntranet', value)"
                        />
                        <div class="hint">内网服务（如内网部署的波塞冬、Prometheus）保持开启即可；关闭后仅可访问公网地址</div>
                    </el-form-item>
                </div>
            </section>
        </el-tab-pane>
    </el-tabs>

    <!-- 单源编辑弹窗：dialogTarget = null 表示新增 -->
    <ObsSourceDialog v-model="dialogOpen" :kind="dialogKind" :source="dialogTarget" @saved="onSourceSaved" />
</template>

<style scoped>
/* 页签容器：顶部页签（外层 SettingsPage 已用左侧 sidebar，这里不再竖排导航） */
.ops-settings-tabs :deep(.el-tabs__header) {
    margin: 0 0 16px;
}

.ops-settings-tabs :deep(.el-tabs__nav-wrap::after) {
    height: 1px;
    background-color: var(--app-line);
}

.ops-settings-tabs :deep(.el-tabs__item) {
    font-size: 13px;
    color: var(--app-text-secondary);
}

.ops-settings-tabs :deep(.el-tabs__item.is-active) {
    color: var(--app-text);
    font-weight: 600;
}

/* 页签内区块：不再套 .section-card 外壳，避免「卡片套页签」双层边框 */
.section-block {
    padding: 2px 0 0;
}

/* 页签顶部的一句话产品描述（讲清这块配置是干嘛的，细节留给各字段的 ? 提示） */
.section-desc {
    margin: -4px 0 16px;
    max-width: 900px;
    font-size: 13px;
    line-height: 1.6;
    color: var(--el-text-color-secondary);
}

/* 卡片内子区块标题（如「采集与排查配置」内的「指标来源」） */
.section-subtitle {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 20px 0 12px;
    padding-top: 16px;
    border-top: 1px solid var(--app-line);
    color: var(--app-text);
    font-size: 14px;
    font-weight: 700;
}

.label-tip-icon {
    margin-left: 4px;
    color: var(--el-text-color-secondary);
    cursor: help;
    vertical-align: -2px;
}

/* 来源状态行：标签 + 地址 + 操作按钮 */
.source-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    min-height: 32px;
}

.source-value {
    font-size: 12px;
    color: var(--app-text-secondary);
    word-break: break-all;
}

.source-btn {
    height: 28px;
    padding: 0 10px;
    font-size: 12px;
    flex-shrink: 0;
}

/* ---- 源清单（指标来源 / 链路来源，Phase 2 多源） ---- */
.source-toolbar {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 12px 0 8px;
}

.source-filter {
    width: 220px;
    flex-shrink: 0;
}

.source-count {
    font-size: 12px;
    color: var(--app-text-tertiary);
}

.toolbar-spacer {
    flex: 1;
}

.source-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
}

.source-item {
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-xs);
    background: rgba(var(--app-text-rgb), 0.02);
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 6px;
}

.source-head {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
}

/* 唯一编码：等宽 + 高亮边框，便于与标签区分 */
.source-code {
    color: var(--app-text);
    border-color: rgba(var(--app-accent-rgb), 0.45);
}

.source-name {
    font-size: 13px;
    color: var(--app-text);
    margin-right: 2px;
}

.source-shape {
    font-size: 12px;
    color: var(--app-text-tertiary);
}

.source-meta {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    font-size: 12px;
}

.source-remark {
    color: var(--app-text-secondary);
}

.source-updated {
    color: var(--app-text-tertiary);
}

.source-actions {
    margin-top: 2px;
}

.source-btn--danger {
    color: var(--el-color-danger, #ef4444);
}

/* 连通测试结果：就地展示（成功回延迟，失败回后端原因） */
.source-result {
    border-radius: var(--app-radius-xs);
    padding: 6px 10px;
    font-size: 12px;
    line-height: 1.6;
    word-break: break-all;
}

.source-result--ok {
    border: 1px solid rgba(var(--app-success-rgb, 34 197 94), 0.35);
    background: rgba(34, 197, 94, 0.06);
    color: var(--app-success);
}

.source-result--error {
    border: 1px solid rgba(var(--app-danger-rgb, 239 68 68), 0.35);
    background: rgba(239, 68, 68, 0.06);
    color: var(--app-danger);
}

.source-tags {
    font-size: 12px;
    color: var(--app-text-secondary);
    line-height: 1.6;
}

/* 按源 ad-hoc 查询：行内展开输入 + 查询按钮 + 按编码提示 */
.source-query {
    display: flex;
    align-items: center;
    gap: 8px;
}

.source-query-input {
    max-width: 420px;
}

.source-query-tip {
    font-size: 12px;
    color: var(--app-text-tertiary);
}

.source-tags-head {
    color: var(--app-text-tertiary);
    margin-bottom: 4px;
}

/* 来源清单失败态：区块内联可见（不依赖全局 toast） */
.hint-error {
    color: var(--el-color-danger);
}

.tag-list {
    margin-top: 6px;
    padding: 8px 10px;
    /* 标签上限提升后列表可能很长：限高 + 纵向滚动，避免把页面撑爆 */
    max-height: 240px;
    overflow-y: auto;
    overflow-x: hidden;
    display: flex;
    flex-direction: column;
    gap: 6px;
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-xs);
    background: rgba(var(--app-text-rgb), 0.03);
}

.tag-item {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    font-size: 12px;
    line-height: 1.5;
}

.tag-name {
    flex-shrink: 0;
    min-width: 96px;
    color: var(--app-text);
}

.tag-values {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    color: var(--app-text-secondary);
    word-break: break-all;
}

/* 取值数 */
.tag-count {
    color: var(--app-text-tertiary);
}

.tag-value-list {
    word-break: break-all;
}
</style>

<!-- el-select 下拉 popper teleport 到 body，scoped（含 :deep）因缺少组件 data-v 祖先而命中不了，
     这里用非 scoped 样式 + popper-class 限定作用域 -->
<style>
/* 选项两行布局：等级名一行，灰色小字含义说明另起一行左对齐 */
.ops-reject-level-popper .el-select-dropdown__item {
    height: auto;
    padding-top: 6px;
    padding-bottom: 6px;
}
.ops-reject-level-popper .reject-level-option {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    line-height: 1.4;
}
.ops-reject-level-popper .reject-level-desc {
    font-size: 12px;
    color: var(--el-text-color-secondary);
    white-space: normal;
}
/* 等级限制 tooltip：限宽 + 分段换行，避免一整行过长 */
.ops-reject-level-tip {
    max-width: 420px;
}
.ops-reject-level-tip div + div {
    margin-top: 4px;
}
</style>
