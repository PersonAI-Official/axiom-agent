<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { QuestionFilled } from '@element-plus/icons-vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { OpsMetricLabelVo, OpsMetricSourceGlobal, OpsTraceSourceGlobal } from '@/api/moudels/ops'
import type { SettingsForm } from './useSettingsForm'
import {
    DEFAULT_OPS_VIRUS_PROC_FP,
    DEFAULT_OPS_VIRUS_LKM_FP,
    DEFAULT_OPS_VIRUS_FILE_PATTERN,
} from './useSettingsForm'
import ObsSourceDialog from '../components/ObsSourceDialog.vue'
import type { ObsSourceKind } from '../components/ObsSourceDialog.vue'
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

// ---- 指标来源 / 链路来源（设置 → 运维配置） ----
// 仅高级模式可配置外部源；其余等级指标统一 SSH 采集，链路来源整块不渲染。
const $api = apiList as { ops: typeof opsApi }
const opsConfig = useOpsConfigStore()
const isAdvanced = computed(() => opsConfig.usageLevel === 'advanced')

const metricCfg = ref<OpsMetricSourceGlobal | null>(null)
const traceCfg = ref<OpsTraceSourceGlobal | null>(null)
const dialogOpen = ref(false)
const dialogKind = ref<ObsSourceKind>('metrics')

// ---- 顶部页签（信息架构拆分）：记住上次停留，非法/不可见值回退第一个 ----
const OPS_SETTINGS_TAB_KEY = 'axiom.opsSettings.tab'
const OPS_TABS = ['patrol', 'alert', 'collect', 'metrics', 'trace', 'security', 'board'] as const
type OpsSettingsTab = (typeof OPS_TABS)[number]
const DEFAULT_OPS_TAB: OpsSettingsTab = OPS_TABS[0]

/** 可见页签：链路源仅高级可见，其余页签对所有等级可见（指标源要能体现 SSH / 外部源） */
const visibleTabNames = computed<OpsSettingsTab[]>(() =>
    isAdvanced.value ? [...OPS_TABS] : OPS_TABS.filter((name) => name !== 'trace'),
)

/** 读取上次停留页签；存储不可用或值非法时回退第一个 */
function readStoredTab(): OpsSettingsTab {
    try {
        const saved = localStorage.getItem(OPS_SETTINGS_TAB_KEY)
        return OPS_TABS.includes(saved as OpsSettingsTab) ? (saved as OpsSettingsTab) : DEFAULT_OPS_TAB
    } catch {
        return DEFAULT_OPS_TAB
    }
}

// lastTab 记「用户上次选的页签」，渲染时按可见性兜底：等级切换/降级不会出现空面板或报错
const lastTab = ref<OpsSettingsTab>(readStoredTab())
const activeTab = computed<OpsSettingsTab>({
    get: () => (visibleTabNames.value.includes(lastTab.value) ? lastTab.value : visibleTabNames.value[0] ?? DEFAULT_OPS_TAB),
    set: (name) => {
        lastTab.value = name
    },
})
watch(lastTab, (name) => {
    try {
        localStorage.setItem(OPS_SETTINGS_TAB_KEY, name)
    } catch {
        /* 存储不可用仅本次不记忆，不影响配置本身 */
    }
})

// 指标标签深钻（标签名 + 取值）
const metricTags = ref<OpsMetricLabelVo[]>([])
const tagsRefreshedAt = ref('')
const tagsLoading = ref(false)
// 标签发现失败原因：区块内联展示（全局 toast 在错误弹窗 errorDialogShowing 时会被抑制）
const tagsError = ref('')
// 是否成功拉取过一次（区分「尚未刷新」与「已刷新但未发现标签」）
const tagsLoaded = ref(false)

// 链路服务列表回显（标准协议）
const traceServices = ref<string[]>([])
const traceServicesSupported = ref(true)
const servicesProbed = ref(false)
const servicesLoading = ref(false)

/** 取地址 host（非法地址原样展示） */
function hostOf(url: string): string {
    try {
        return new URL(url).host || url
    } catch {
        return url
    }
}

/** 是否已配置外部指标源（非高级模式一律视为 SSH 采集） */
const metricConfigured = computed(() => isAdvanced.value && Boolean(metricCfg.value?.url?.trim()))

/** 当前指标采集方式：未配置外部指标源即 SSH 采集 */
const metricSourceText = computed(() => {
    const url = isAdvanced.value ? metricCfg.value?.url?.trim() : ''
    return url ? `外部指标源：${hostOf(url)}` : 'SSH 采集'
})

/**
 * 指标来源形态（标签从哪来）：
 * 原生 Prometheus 走 /api/v1/labels + /api/v1/label/<name>/values 发现标签；
 * 业务封装自定义端点无标准 labels 接口，按「标签发现查询」（缺省 up）查询后从响应序列的标签里提取
 */
const metricSourceForm = computed(() => {
    if (!metricConfigured.value) return ''
    return metricCfg.value?.apiType === 'custom'
        ? '业务封装自定义端点（按「标签发现查询」发起查询，从响应序列中提取标签）'
        : 'Prometheus 原生（标签走 /api/v1/labels）'
})

/** 标签区块状态：idle（尚未刷新）/ loading（刷新中）/ error（失败）/ ok（已发现）/ empty（未发现） */
const tagsState = computed<'idle' | 'loading' | 'error' | 'ok' | 'empty'>(() => {
    if (tagsLoading.value) return 'loading'
    if (tagsError.value) return 'error'
    if (!tagsLoaded.value) return 'idle'
    return metricTags.value.length ? 'ok' : 'empty'
})

/** 从 invokeCommand 抛出的错误取可展示原因（业务错误与原生错误都已带 message） */
function errorReason(err: unknown): string {
    const msg = err instanceof Error ? err.message : String(err ?? '')
    return msg.trim() || '未知错误'
}

/** 标签头行数量：后端不做截断，按实际返回条数展示 */
const tagsCount = computed(() => metricTags.value.length)

async function loadSources() {
    // 来源接口均要求高级等级（后端 require_advanced）：非高级模式固定 SSH 采集，
    // 不发起调用（否则开页即弹「该功能仅高级使用等级可用」），仅展示只读提示。
    if (!isAdvanced.value) {
        metricCfg.value = null
        traceCfg.value = null
        metricTags.value = []
        tagsRefreshedAt.value = ''
        tagsError.value = ''
        tagsLoaded.value = false
        traceServices.value = []
        servicesProbed.value = false
        return
    }
    try {
        metricCfg.value = await $api.ops.metricSourceGlobalGet()
    } catch {
        /* invokeCommand 已统一弹错 */
    }
    try {
        traceCfg.value = await $api.ops.traceSourceGlobalGet()
    } catch {
        /* invokeCommand 已统一弹错 */
    }
    // 未配置外部指标源时不去发现标签（避免无谓报错），由「刷新标签」按需触发
    if (metricCfg.value?.url?.trim()) void loadTags(false)
}

async function loadTags(refresh: boolean) {
    // 未配置外部指标源：明确提示，不空跑（后端标签发现依赖已保存的指标源配置）
    if (!metricConfigured.value) {
        tagsError.value = '请先配置指标源'
        ElMessage.warning('请先配置指标源')
        return
    }
    tagsError.value = ''
    try {
        tagsLoading.value = true
        const data = await $api.ops.metricTags(refresh)
        metricTags.value = data?.labels ?? []
        tagsRefreshedAt.value = data?.refreshedAt ?? ''
        tagsLoaded.value = true
    } catch (err) {
        // 全局提示仍由 invokeCommand 负责（不吞），这里补区块内联原因：
        // errorDialogShowing 为真时 toast 会被抑制，只靠全局提示会看起来「没反应」
        tagsError.value = errorReason(err)
    } finally {
        tagsLoading.value = false
    }
}

async function loadTraceServices() {
    try {
        servicesLoading.value = true
        const data = await $api.ops.traceServices()
        traceServices.value = data?.services ?? []
        traceServicesSupported.value = data?.supported !== false
        servicesProbed.value = true
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        servicesLoading.value = false
    }
}

function openObsDialog(kind: ObsSourceKind) {
    dialogKind.value = kind
    dialogOpen.value = true
}

// 设置页在该面板可见且切到「运维配置」页签时才拉取来源配置（等级切换后即时重算）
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
                <p class="section-desc">指标越线或异常波动自动告警，并按防抖窗口限流自动排查；开启自动修复后，常见故障交由智能体处置，高风险动作按等级拦截。</p>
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
                            <span>允许服务器告警分析处理 LLM 自动修复说明</span>
                            <el-tooltip content="该说明会注入服务器告警分析处理智能体的提示词，限定允许自动修复的场景范围；范围外的问题仅分析原因并给出建议。" placement="top">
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
                            <span>允许数据库告警分析处理 LLM 自动修复说明</span>
                            <el-tooltip content="该说明会注入数据源告警分析处理智能体的提示词，限定允许自动修复的场景范围；范围外的问题仅分析原因并给出建议，以此控制数据库修复范围。" placement="top">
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
                <div class="section-title">采集与排查配置</div>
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
        </el-tab-pane>
        <el-tab-pane label="指标源" name="metrics">
            <section class="section-block">
                <div class="section-subtitle">指标来源</div>
                <p class="section-desc">默认用 SSH 采集；接入外部指标源后，资源指标改由它提供，SSH 继续负责服务、进程与端口探测。</p>
                <div class="section-grid">
                    <el-form-item class="span-2">
                        <template #label>
                            <span>当前采集方式</span>
                            <el-tooltip
                                content="未配置外部指标源时统一使用 SSH 采集（运行完整采集脚本，服务/容器/访问探测不可替代）；配置外部指标源后为混合采集（mixed）：资源指标取自外部源并与 SSH 采集做字段级 merge，SSH 采集继续运行，仍负责服务/进程/端口探测与告警。"
                                placement="top"
                            >
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <div class="source-row">
                            <el-tag :type="metricConfigured ? 'success' : 'info'" size="small" effect="plain">
                                {{ metricConfigured ? '外部指标源' : 'SSH 采集' }}
                            </el-tag>
                            <span class="ops-mono source-value">{{ metricSourceText }}</span>
                            <button
                                type="button"
                                v-if="isAdvanced"
                                class="ops-btn-ghost source-btn"
                                @click="openObsDialog('metrics')"
                            >
                                配置
                            </button>
                        </div>
                        <div v-if="!isAdvanced" class="hint">当前等级固定使用 SSH 采集；升级到高级模式可配置外部指标源。</div>
                    </el-form-item>
                    <el-form-item v-if="isAdvanced" class="span-2">
                        <template #label>
                            <span>指标标签（tag）</span>
                            <el-tooltip
                                content="标签用于按维度过滤深钻（如 instance / job / application）：Prometheus 原生源走 /api/v1/labels + /api/v1/label/{name}/values 发现；业务封装自定义端点无标准 labels 接口，由「标签发现查询」（缺省 up）发起查询后从响应序列的标签里提取。标签与每标签取值均全量返回（不做截断），列表可滚动查看。"
                                placement="top"
                            >
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <div class="source-row">
                            <span class="ops-mono-tag tags-time" :class="{ 'tags-time--error': tagsState === 'error' }">
                                <template v-if="tagsState === 'loading'">正在刷新标签…</template>
                                <template v-else-if="tagsState === 'error'">刷新失败</template>
                                <template v-else-if="tagsState === 'ok'">共 {{ tagsCount }} 个标签<template v-if="tagsRefreshedAt"> · 刷新于 {{ tagsRefreshedAt }}</template></template>
                                <template v-else-if="tagsState === 'empty'">未发现标签<template v-if="tagsRefreshedAt"> · 刷新于 {{ tagsRefreshedAt }}</template></template>
                                <template v-else>尚未刷新</template>
                            </span>
                            <button
                                type="button"
                                class="ops-btn-ghost source-btn"
                                :disabled="tagsLoading"
                                @click="loadTags(true)"
                            >
                                {{ tagsLoading ? '刷新中…' : '刷新标签' }}
                            </button>
                            <button
                                v-if="tagsState === 'error'"
                                type="button"
                                class="ops-btn-ghost source-btn"
                                :disabled="tagsLoading"
                                @click="loadTags(true)"
                            >
                                重试
                            </button>
                        </div>
                        <!-- 失败：区块内联原因 + 重试（全局提示在错误弹窗显示时会被抑制，必须就地可见） -->
                        <div v-if="tagsState === 'error'" class="hint hint-error">
                            刷新失败：{{ tagsError }}
                            <template v-if="!metricConfigured">（请先在「当前采集方式」点「配置」填写指标源地址与域名白名单）</template>
                        </div>
                        <div v-else-if="tagsState === 'ok'" class="tag-list">
                            <div v-for="tag in metricTags" :key="tag.name" class="tag-item">
                                <span class="ops-mono tag-name">{{ tag.name }}</span>
                                <span class="tag-values">
                                    <span class="tag-count">
                                        取值 {{ tag.values.length }} 个：
                                    </span>
                                    <span class="tag-value-list">{{ tag.values.join('、') || '—' }}</span>
                                </span>
                            </div>
                        </div>
                        <div v-else-if="tagsState === 'empty'" class="hint">
                            未发现标签：指标源可连通，但本次发现未取到标签。原生源查 /api/v1/labels，业务封装端点从轻量查询的响应序列中提取；确认该端点近期有数据后可重试。
                        </div>
                        <div v-else-if="tagsState === 'idle'" class="hint">
                            <template v-if="metricConfigured">点「刷新标签」按来源形态发现标签：{{ metricSourceForm }}。</template>
                            <template v-else>尚未配置指标源：请先在「当前采集方式」点「配置」填写地址与白名单，再刷新标签。</template>
                        </div>
                    </el-form-item>
                </div>
            </section>
        </el-tab-pane>
        <el-tab-pane v-if="isAdvanced" label="链路源" name="trace">
            <section class="section-block">
                <div class="section-title">链路来源</div>
                <p class="section-desc">接入链路服务后，可追踪一次请求在各服务间的耗时，定位慢在哪一跳。</p>
                <div class="section-grid">
                    <el-form-item class="span-2">
                        <template #label>
                            <span>当前链路源</span>
                            <el-tooltip
                                content="链路源仅支持标准协议（Jaeger HTTP API）：填 Jaeger Query 服务地址，后端自动补 /api/... 路径；不支持业务封装 / 自定义端点。"
                                placement="top"
                            >
                                <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                            </el-tooltip>
                        </template>
                        <div class="source-row">
                            <el-tag :type="traceCfg?.url ? 'success' : 'info'" size="small" effect="plain">
                                {{ traceCfg?.url ? '已配置' : '未配置' }}
                            </el-tag>
                            <span class="ops-mono source-value">
                                {{ traceCfg?.url ? `标准 Jaeger · ${hostOf(traceCfg.url)}` : '标准协议（Jaeger HTTP API）' }}
                            </span>
                            <button type="button" class="ops-btn-ghost source-btn" @click="openObsDialog('tracing')">配置</button>
                            <button
                                type="button"
                                class="ops-btn-ghost source-btn"
                                :disabled="servicesLoading || !traceCfg?.url"
                                @click="loadTraceServices"
                            >
                                {{ servicesLoading ? '探测中…' : '探测服务列表' }}
                            </button>
                        </div>
                        <div v-if="servicesProbed" class="hint">
                            <template v-if="!traceServicesSupported">该链路源未提供标准服务列表接口</template>
                            <template v-else-if="traceServices.length">已发现 {{ traceServices.length }} 个服务：{{ traceServices.join('、') }}</template>
                            <template v-else>未发现服务（检查地址/白名单或该实例暂无数据）</template>
                        </div>
                    </el-form-item>
                </div>
            </section>
        </el-tab-pane>
        <el-tab-pane label="安全" name="security">
            <section class="section-block">
                <div class="section-title">病毒特征库（危险扫描）</div>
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
                <div class="section-title">SQL 控制台</div>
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
                <div class="section-title">看板 HTTP 数据源</div>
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

    <ObsSourceDialog v-model="dialogOpen" :kind="dialogKind" @saved="loadSources" />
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

/* 作为页签首个元素的分隔标题不再画分隔线（原为卡片内子区块之间的分隔） */
.section-block > .section-subtitle:first-child {
    margin-top: 0;
    padding-top: 0;
    border-top: none;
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

.tags-time {
    color: var(--app-text-tertiary);
}

/* 标签区块失败态：区块内联可见（不依赖全局 toast） */
.tags-time--error {
    color: var(--el-color-danger);
}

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
