<script setup lang="ts">
import { ref, computed, onMounted, watch, type Component } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import {
    Search,
    Plus,
    Trash2,
    CalendarClock,
    Zap,
    Activity,
    MemoryStick,
    Database,
    ShieldCheck,
    ShieldAlert,
    Archive,
    FileCog,
    Container,
    FileText,
    Cog,
    Eye,
    Pencil,
    Lock,
    Gauge,
    BarChart3,
    TrendingUp,
    ArrowRight,
    ArrowDown,
    Radar,
    ScanSearch,
    Crosshair,
    Wrench,
    Repeat,
    RotateCcw,
    DatabaseBackup,
    ListChecks,
    BellRing,
    FileSearch,
    Globe,
    Clock,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Modal from '../components/Modal.vue'
import CronPicker from '../components/CronPicker.vue'
import { useOpsScheduleStore } from '../stores/schedule'
import { useOpsServersStore } from '../stores/servers'
import { useOpsDatasourcesStore } from '../stores/datasources'
import { useOpsConfigStore } from '../stores/config'
import { formatTime, formatFullTime } from '../meta'
import apiList from '@/api/apiList'
import type configApi from '@/api/moudels/config'
import type { ScheduleTask, BuiltinScheduleConfig } from '../types'

const $api = apiList as { config: typeof configApi }

const store = useOpsScheduleStore()
const serversStore = useOpsServersStore()
const datasourcesStore = useOpsDatasourcesStore()
const modalOpen = ref(false)
const opsConfig = useOpsConfigStore()

// 高级等级专属内容：自动化流程 tab 与内置任务（采集/聚合/告警/扫描引擎均仅高级运行）
const isAdvanced = computed(() => opsConfig.usageLevel === 'advanced')

// 页内 tab：任务管理 / 自动化流程
const activeTab = ref<'tasks' | 'flow'>('tasks')
// 等级降级或非高级时强制停留在任务管理 tab
watch(isAdvanced, (v) => {
    if (!v) activeTab.value = 'tasks'
}, { immediate: true })

// 自动化流程：并行采集（自动扫描 / 服务器指标采集 / 数据库指标采集）→ 隐患识别 → 故障定位 → 自动修复 → 生成完整报告
interface PipelineStage {
    id: string
    title: string
    tagline: string
    icon: Component
    substeps: string[]
    points: string[]
}

// 并行采集环节汇入隐患识别的数据流标注（显示在汇聚箭头上）
const pipelineConvergeLabel = '越限 / 命中汇聚写入告警'

// 顺序环节之间的数据流标注（显示在流程图箭头上）
const pipelineLinks = ['聚合并触发 AI', '结论驱动修复', '全程归档沉淀']

// LLM 分析处理触发时机（防抖窗口与并发上限读取系统配置，见 loadBuiltinConfig）

// 并行采集环节：自动扫描 / 服务器指标采集 / 数据库指标采集三路并行、无先后顺序，
// 要点中的周期数值实时读取系统配置与任务列表
const pipelineSources = computed<PipelineStage[]>(() => [
    {
        id: 'scan',
        title: '自动扫描',
        tagline: '规则引擎主动深度体检每台纳管服务器',
        icon: Radar,
        substeps: ['扫描规则引擎', 'Cron 巡检任务'],
        points: [
            '内置 137 条只读扫描规则，覆盖安全基线、故障征兆、异常隐患三大类',
            '新服务器接入自动创建三级分级扫描任务：高危每日 02:00 定点、中危每 8 小时、低危每 3 分钟',
            `Cron 定时巡检任务由运维智能体按时触发，发现服务异常自动写入告警并排查原因，当前共 ${flowTaskItems.value.length} 项任务在运行`,
            '最多 8 台服务器并发扫描，进度实时推送；重启后中断任务自动补跑',
        ],
    },
    {
        id: 'servermetric',
        title: '服务器指标采集',
        tagline: '周期采样服务器核心指标，越限自动写入告警',
        icon: Gauge,
        substeps: ['指标采样 ' + formatInterval(builtinConfig.value.collectSec), '聚合 / 预测 / 报表'],
        points: [
            '指标采样器每 ' + formatInterval(builtinConfig.value.collectSec) + ' 采集 CPU、内存、磁盘等核心指标写入时序库，阈值越限自动写入告警',
            '指标聚合、智能预测、报表生成等内置定时任务周期运行，采样异常与容量预测结果同样自动写入告警',
        ],
    },
    {
        id: 'dbmonitor',
        title: '数据库指标采集',
        tagline: '数据源指标周期采样与安全基线巡检，异常自动告警',
        icon: Database,
        substeps: ['指标采样 ' + formatInterval(builtinConfig.value.dbCollectSec), '阈值与失联告警', '安全巡检 ' + formatInterval(builtinConfig.value.dbScanSec)],
        points: [
            '数据源指标采集器每 ' + formatInterval(builtinConfig.value.dbCollectSec) + ' 对在线数据源并发采样，覆盖连接会话、锁等待、缓存效率、复制状态、空间容量、QPS/TPS 与慢查询等七大类指标',
            '连接使用率、慢查询、死锁、主从延迟、事务回滚率等阈值越限自动写入告警；探测连续失败判定数据源失联，恢复后自动解除',
            `数据库安全巡检每 ${formatInterval(builtinConfig.value.dbScanSec)} 执行，8 条只读 SQL/Redis 探测规则覆盖空口令、root 远程登录、权限过宽、监听地址、Redis 未授权访问等基线检查`,
            `采样明细按每 ${formatInterval(builtinConfig.value.dbAggregateHourlySec)} / ${formatInterval(builtinConfig.value.dbAggregateDailySec)} 聚合为小时级与日级数据（avg/min/max/p95），供趋势分析与容量判断`,
            '数据库告警同样进入待排查队列，由 LLM 智能体分析根因，自动修复场景受 opsDbAutoFixScope 限定，范围外一律只读',
        ],
    },
])

// 顺序环节详情：隐患识别 → 故障定位 → 自动修复 → 生成完整报告，
// 要点中的防抖/并发等数值实时读取系统配置
const pipelineStages = computed<PipelineStage[]>(() => [
    {
        id: 'finding',
        title: '隐患识别',
        tagline: '统一隐患模型，自动分级、去重与跟踪',
        icon: ScanSearch,
        substeps: ['三类三级分级', '指纹去重', '聚合告警通知'],
        points: [
            '命中即生成隐患记录：安全 / 故障 / 异常三类，info / warning / critical 三级',
            '同服务器同规则指纹去重，重复命中只刷新时间，不产生告警噪音',
            '阈值告警 + 3σ 异常检测 + 线性回归趋势预测多路识别，磁盘耗尽提前预警',
            '整轮命中聚合为一条「自动扫描」告警并自动通知，避免告警风暴',
            '隐患消除后复扫自动标记已解决，形成发现—验证闭环',
        ],
    },
    {
        id: 'locate',
        title: '故障定位',
        tagline: 'LLM 智能体接管告警，多步推理定位根因',
        icon: Crosshair,
        substeps: ['ReAct 多步推理', '21 个运维工具', '子智能体并行'],
        points: [
            '新告警写入即进入待排查队列，由后台轮询自动拾取驱动 AI 排查，无需人工派单',
            'ReAct 多步推理循环驱动 21 个运维工具，自主执行命令收集证据链',
            '子智能体并行诊断，多台服务器、多个服务分头排查',
            `同服务器同指标 ${builtinConfig.value.analyzeDebounceMin} 分钟防抖、并发上限 ${builtinConfig.value.analyzeConcurrency}、单次 30 分钟超时，重启自动恢复未完成的排查`,
            '排查结论（根因与处置建议）自动回写告警详情',
        ],
    },
    {
        id: 'fix',
        title: '自动修复',
        tagline: '风险分级管控下的安全自动化处置',
        icon: Wrench,
        substeps: ['风险五级判定', '修复前自动备份', '失败一键回滚'],
        points: [
            '命令风险五级判定：黑名单正则 + LLM 语义判定 + 本地回退三道防线',
            '安全级修复动作自动放行执行，高危操作保留人工确认兜底',
            '文件变更前自动备份远端快照，修复失败可一键回滚',
            '修复后复扫验证隐患是否消除，结果回流更新状态',
            '每条命令全程审计留痕，可追溯、可复盘',
        ],
    },
    {
        id: 'report',
        title: '生成完整报告',
        tagline: '处置成果自动沉淀，周期性报表不断档',
        icon: FileText,
        substeps: ['排查报告回写', '日/周/月报', 'Excel 导出'],
        points: [
            '每次 AI 排查完成即时刷新当日告警分析报告（当日累计，不依赖定时），扫描命中同步归档隐患台账',
            `日报 ${builtinConfig.value.reportDailyTime}、周报 周一 ${builtinConfig.value.reportWeeklyTime}、月报 每月 1 日 ${builtinConfig.value.reportMonthlyTime} 自动生成`,
            '报表覆盖资源概览、告警趋势、SLA 与健康度排名，支持 Excel 导出',
            '应用启动自动补生成最近一份日报，报告不因停机断档',
        ],
    },
])

// 闭环兜底设计原则
const safetyPrinciples = [
    { icon: DatabaseBackup, text: '修复前自动备份，失败必回滚' },
    { icon: ShieldCheck, text: '白名单动作才自动执行，高危保留确认' },
    { icon: ListChecks, text: '全程审计留痕，每条命令可追溯' },
    { icon: RotateCcw, text: '超时与重启自动恢复，流程不中断' },
]

// 风险分级体系：自动化流程中的危险等级定义
// - 扫描隐患分级（隐患识别阶段，三级，见 ops_scan_engine.rs）
// - 命令执行风险分级（自动修复阶段，五级，见 ops_command_risk_judge.rs）
interface RiskLevelItem {
    level: string
    name: string
    definition: string
    control: string
    tone: 'ok' | 'warn' | 'danger' | 'accent'
}

const scanRiskLevels: RiskLevelItem[] = [
    {
        level: 'info',
        name: '初等',
        definition: '轻微或潜在隐患：不直接影响服务可用性，提示关注',
        control: '每 3 分钟高频扫描',
        tone: 'accent',
    },
    {
        level: 'warning',
        name: '中等',
        definition: '明显隐患：可能影响稳定性或安全，需尽快处理',
        control: '每 8 小时扫描',
        tone: 'warn',
    },
    {
        level: 'critical',
        name: '高等',
        definition: '严重隐患：安全风险或故障征兆，需优先处置',
        control: '每日 02:00 定点深度扫描',
        tone: 'danger',
    },
]

const commandRiskLevels: RiskLevelItem[] = [
    {
        level: 'safe',
        name: '安全',
        definition: '纯只读：查询、诊断、状态采集',
        control: '白名单动作自动放行',
        tone: 'ok',
    },
    {
        level: 'low',
        name: '低危',
        definition: '可回滚的轻微变更：创建普通文件、启动服务、读取并写日志',
        control: '自动执行',
        tone: 'accent',
    },
    {
        level: 'medium',
        name: '中危',
        definition: '有限变更：写应用层文件、重载配置、安装/更新包、创建清理临时文件',
        control: '按确认阈值判定',
        tone: 'accent',
    },
    {
        level: 'high',
        name: '高危',
        definition: '重要变更：删除/清理数据、重启或停止服务、修改系统配置、批量操作',
        control: '保留人工确认兜底',
        tone: 'warn',
    },
    {
        level: 'critical',
        name: '严重',
        definition: '不可逆破坏性操作：rm -rf 关键路径、mkfs、dd 写设备、fork 炸弹、关机等',
        control: '直接拦截，必须人工确认',
        tone: 'danger',
    },
]

// 流程图「定时任务」节点：完整列出系统内置任务与用户创建的任务
const flowTaskItems = computed(() => [
    ...builtinTasks.map((t) => ({
        id: t.id,
        name: t.name,
        schedule: builtinSchedules.value[t.id],
        icon: t.icon,
    })),
    ...store.tasks.map((t) => ({
        id: t.id,
        name: t.name,
        schedule: t.cronExpression,
        icon: CalendarClock,
    })),
])

onMounted(() => {
    store.init().catch(() => ElMessage.error('自动化任务加载失败'))
    loadBuiltinConfig().catch(() => ElMessage.error('内置任务周期配置加载失败'))
    // 目标多选选项：服务器 / 数据源全量清单（失败不阻断页面）
    serversStore.load().catch(() => {})
    datasourcesStore.load().catch(() => {})
})

const emptyForm = () => ({
    name: '',
    description: '',
    cronExpression: '',
    taskContent: '',
    targetType: 'server' as 'server' | 'database',
    targetIds: [] as string[],
    taskType: 'dialog' as 'dialog' | 'script',
    scriptContent: '',
    matchValue: '',
})

const form = ref(emptyForm())

// 任务目标展示文案：类型 + 全部 / 目标名称列表
function targetLabel(t: ScheduleTask): string {
    const typeName = t.targetType === 'database' ? '数据库' : '服务器'
    if (!t.targetIds.length) return `${typeName} · 全部`
    const source: { id: string; name: string }[] =
        t.targetType === 'database' ? datasourcesStore.datasources : serversStore.servers
    const names = t.targetIds.map((id) => source.find((s) => s.id === id)?.name ?? id)
    return `${typeName} · ${names.join('、')}`
}

interface ScheduleTemplate {
    id: string
    name: string
    description: string
    cronExpression: string
    taskContent: string
    /** 预填的巡检目标类型（缺省 server） */
    targetType?: 'server' | 'database'
    icon: Component
}

// 快速运维自动化任务模版，点击卡片预填表单
const templates: ScheduleTemplate[] = [
    {
        id: 't1',
        name: '每日服务巡检',
        description: '每天 07:30 巡检服务器核心服务（nginx、数据库、缓存）状态，异常自动写入告警。',
        cronExpression: '30 7 * * *',
        taskContent: '巡检全部服务器的 nginx、postgresql、redis 等核心服务状态，发现异常服务写入告警并排查原因',
        icon: Activity,
    },
    {
        id: 't2',
        name: 'Web 服务可用性巡检',
        description: '每 30 分钟探测关键 Web / API 接口的可用性与响应耗时，异常自动写入告警。',
        cronExpression: '*/30 * * * *',
        taskContent: '探测服务器上关键 Web 与 API 接口的可访问性与响应耗时，接口不可达或响应过慢时写入告警并分析原因',
        icon: Globe,
    },
    {
        id: 't3',
        name: '凌晨日志清理',
        description: '每天 03:00 清理 7 天前的日志与临时文件，释放磁盘空间。',
        cronExpression: '0 3 * * *',
        taskContent: '清理服务器上 7 天前的日志文件与临时文件，清理前后对比磁盘占用并记录释放的空间',
        icon: Trash2,
    },
    {
        id: 't4',
        name: '内存泄漏排查',
        description: '每 2 小时检查内存占用 Top 进程，识别持续增长的疑似泄漏进程。',
        cronExpression: '0 */2 * * *',
        taskContent: '查看内存占用最高的进程，与历史数据对比，识别内存持续增长的可疑进程并给出处置建议',
        icon: MemoryStick,
    },
    {
        id: 't5',
        name: '关键日志异常监控',
        description: '每小时检查最近一小时新增的系统与应用日志，发现 OOM、超时、连接拒绝等异常关键字即告警。',
        cronExpression: '20 * * * *',
        taskContent: '检查系统与应用日志中最近一小时新增的异常（OOM、执行超时、连接拒绝、锁等待等关键字），发现新增异常写入告警并给出处理建议',
        icon: FileSearch,
    },
    {
        id: 't6',
        name: '证书到期检查',
        description: '每周一 09:00 检查 HTTPS 证书有效期，30 天内到期提前告警。',
        cronExpression: '0 9 * * 1',
        taskContent: '检查所有域名的 HTTPS 证书有效期，剩余 30 天内到期的证书写入告警并提示续期',
        icon: ShieldCheck,
    },
    {
        id: 't7',
        name: '备份完整性校验',
        description: '每天 05:00 校验最近一次备份的完整性与可恢复性，失败立即告警。',
        cronExpression: '0 5 * * *',
        taskContent: '校验最近一次备份文件的完整性与可恢复性，校验失败写入告警并说明原因',
        icon: Archive,
    },
    {
        id: 't8',
        name: 'Nginx 配置巡检',
        description: '每天 06:30 检查 Nginx 配置语法与运行状态，配置错误写入告警。',
        cronExpression: '30 6 * * *',
        taskContent: '检查 Nginx 配置语法是否正确、服务运行状态是否正常，发现配置错误写入告警',
        icon: FileCog,
    },
    {
        id: 't9',
        name: 'NTP 时间同步巡检',
        description: '每周一 09:30 检查各服务器 NTP 时间同步状态与时钟偏移，偏差过大自动写入告警。',
        cronExpression: '30 9 * * 1',
        taskContent: '检查各服务器 NTP 时间同步状态与系统时钟偏移，与标准时间偏差超过阈值（如 5 秒）写入告警并给出校准建议',
        icon: Clock,
    },
    {
        id: 't10',
        name: '容器健康检查',
        description: '每小时检查 Docker 容器运行状态与重启次数，异常容器自动上报。',
        cronExpression: '15 * * * *',
        taskContent: '检查 Docker 容器运行状态与重启次数，发现异常退出或频繁重启的容器写入告警',
        icon: Container,
    },
    {
        id: 't11',
        name: '安全补丁巡检',
        description: '每周三 10:00 检查系统安全补丁与漏洞公告，输出待处理清单。',
        cronExpression: '0 10 * * 3',
        taskContent: '检查操作系统与关键组件的安全补丁情况，输出待安装补丁清单与风险提示',
        icon: ShieldAlert,
    },
    {
        id: 't12',
        name: '每周运维周报',
        description: '每周五 17:00 汇总本周告警与巡检结果，自动生成运维周报。',
        cronExpression: '0 17 * * 5',
        taskContent: '汇总本周告警记录、巡检结果与资源使用趋势，生成一份运维周报',
        icon: FileText,
    },
]

// 点击模版卡片：预填表单并打开新增弹窗
function applyTemplate(t: ScheduleTemplate) {
    form.value = {
        ...emptyForm(),
        name: t.name,
        description: t.description,
        cronExpression: t.cronExpression,
        taskContent: t.taskContent,
        targetType: t.targetType ?? 'server',
    }
    modalOpen.value = true
}

// ─── 系统内置任务（后端引擎驱动，周期可通过系统配置编辑）────────────
interface BuiltinTask {
    id: string
    name: string
    description: string
    detail: string
    icon: Component
    /** 周期是否可在页面编辑（默认 true；后端固定周期的任务置 false，仅展示详情） */
    editable?: boolean
}

const builtinTasks: BuiltinTask[] = [
    {
        id: 'b1',
        name: '服务器指标采样',
        description: '采集非离线服务器的 CPU、内存、磁盘等核心指标。',
        detail: '由后端指标采集器驱动，采样结果写入时序库，作为仪表盘、趋势与告警的数据源；采样间隔对应配置键 opsCollectIntervalSec（10–3600 秒）。',
        icon: Gauge,
    },
    {
        id: 'b2',
        name: '指标聚合',
        description: '采样明细聚合为小时级与日级数据，供趋势分析与报表使用。',
        detail: '按小时级与日级间隔聚合采样明细（opsAggregateHourlyIntervalSec / opsAggregateDailyIntervalSec），日级聚合时同时执行保留清理：采样明细保留 24 小时、小时级数据保留 30 天、日级数据保留 1 年。',
        icon: BarChart3,
    },
    {
        id: 'b3',
        name: '智能预测',
        description: '基于聚合时序进行容量与趋势预测，输出容量建议。',
        detail: '预测引擎按配置周期运行（opsPredictionIntervalSec），基于日级聚合数据输出磁盘容量等预测结果，并自动清理过期的预测数据。',
        icon: TrendingUp,
    },
    {
        id: 'b4',
        name: '运维报表生成',
        description: '自动生成日、周、月运维报表，可在报表中心查看。',
        detail: '报表引擎每 10 分钟检查一次生成时点（opsReportDailyTime / opsReportWeeklyTime / opsReportMonthlyTime），到点自动生成对应周期报表；应用启动时会自动补生成最近一份日报。',
        icon: FileText,
    },
    {
        id: 'b5',
        name: '告警分析处理',
        description: '超阈值告警自动联动 AI 排查，可自动修复场景内故障。',
        detail: '后台按轮询间隔（opsAnalyzePollIntervalSec，默认 5 分钟）扫描待排查告警；仅开启「智能分析」后才启动运维智能体分析根因并回写结论。同服务器同指标在防抖窗口（opsAnalyzeDebounceMin）内只排查一次，并发上限受 opsAnalyzeConcurrency 控制；开启自动处理（opsAlertAutoHandle=true，默认）时可在允许场景内执行修复性命令，失联告警始终只读。',
        icon: BellRing,
    },
    {
        id: 'b6',
        name: '数据库指标采样',
        description: '采集在线数据源的连接会话、锁等待、缓存、复制、容量等七大类指标。',
        detail: '由后端数据源指标采集器驱动，每轮重读采样间隔（opsDbCollectIntervalSec，10–3600 秒），对状态非离线的数据源并发采样（最多 8 个并发），覆盖连接与会话、锁与并发、缓存效率、复制状态、空间容量、QPS/TPS、慢查询等七大类指标写入时序库；连接使用率、慢查询、死锁、主从延迟、回滚率等阈值越限自动写入告警，探测连续失败（opsDbOfflineFailCount，默认 3 次）判定数据源失联并告警，恢复后自动解除；采样明细保留 opsDbMetricRetentionHours（默认 24 小时）。',
        icon: Database,
    },
    {
        id: 'b7',
        name: '数据库指标聚合',
        description: '数据源采样明细聚合为小时级与日级数据，供趋势分析使用。',
        detail: '按小时级与日级间隔聚合数据源采样明细（opsDbAggregateHourlyIntervalSec / opsDbAggregateDailyIntervalSec），产出 avg/min/max/p95 统计值供趋势分析；日级聚合时同时执行保留清理：小时级数据保留 30 天、日级数据保留 1 年，并清理 SQL 执行记录（opsDbSqlExecRecordRetentionDays，默认 90 天）。',
        icon: BarChart3,
    },
    {
        id: 'b8',
        name: '数据库安全巡检',
        description: '每小时对纳管数据源执行数据库安全基线巡检。',
        detail: '由扫描引擎内置创建默认任务「默认数据库安全巡检」，巡检周期可通过「编辑」调整（opsDbScanIntervalSec，5 分钟 – 1 天），保存后立即生效；内置 8 条只读 SQL/Redis 探测规则，覆盖空口令、root 远程登录、权限过宽、监听地址、大表与 Redis 未授权访问 / 保护模式 / 危险命令等基线检查，命中生成隐患并聚合为告警。',
        icon: ShieldCheck,
    },
]

const detailTask = ref<BuiltinTask | null>(null)

// 内置任务周期配置：进入页面时从系统配置读取，编辑保存后立即生效
const builtinConfig = ref<BuiltinScheduleConfig>({
    collectSec: 60,
    aggregateHourlySec: 3600,
    aggregateDailySec: 86400,
    predictionSec: 86400,
    reportDailyTime: '00:05',
    reportWeeklyTime: '00:10',
    reportMonthlyTime: '00:15',
    analyzeDebounceMin: 30,
    analyzeConcurrency: 2,
    analyzePollSec: 300,
    smartAnalysis: false,
    alertAutoHandle: true,
    scriptConfirmLevelExec: 'low',
    scriptConfirmPermissionExec: 'run',
    scriptConfirmLevelLocal: 'low',
    scriptConfirmPermissionLocal: 'run',
    alertCpuThreshold: 90,
    alertMemoryThreshold: 85,
    alertDiskThreshold: 85,
    alertSpikePercent: 300,
    alertOfflineFailCount: 3,
    dbCollectSec: 60,
    dbAggregateHourlySec: 3600,
    dbAggregateDailySec: 86400,
    dbScanSec: 3600,
})

// 确认执行等级文案（与 ops_command_risk_judge.rs 的 needs_confirmation 阈值语义一致）
const confirmLevelTextOf = (level: string): string => {
    switch (level) {
    case 'critical':
        return '仅非常危险（critical）需要人工确认，其余自动执行'
    case 'high':
        return '高危（high）及以上需要人工确认'
    case 'medium':
        return '中危（medium）及以上需要人工确认'
    case 'low':
        return '低危（low）及以上需要人工确认'
    case 'safe':
        return '所有等级均需人工确认（最严格）'
    case 'auto':
        return '所有等级自动执行，无需人工确认'
    default:
        return `确认阈值 ${level}`
    }
}
// 本地（localRunCommand）/ 远程（remoteRunCommand）脚本执行工具的确认执行等级：
// 「每次询问」按等级门槛展示；「直接执行」= 自动执行（不确认）
// 其他内部确认工具（文件/本地变更）配了「每次询问」的一并列出
const otherAskTools = ref<Array<{ name: string; level: string }>>([])
const confirmLevelText = computed(() => {
    const describe = (perm: string, level: string) =>
        perm === 'ask' ? `每次询问 · ${confirmLevelTextOf(level)}` : '直接执行 · 自动执行（不确认）'
    const exec = builtinConfig.value.scriptConfirmPermissionExec
    const local = builtinConfig.value.scriptConfirmPermissionLocal
    const base = `远程脚本执行（remoteRunCommand）：${describe(exec, builtinConfig.value.scriptConfirmLevelExec)}；本地脚本执行（localRunCommand）：${describe(local, builtinConfig.value.scriptConfirmLevelLocal)}`
    const others = otherAskTools.value.map(
        (t) => `${t.name}：每次询问 · ${confirmLevelTextOf(t.level)}`
    )
    return others.length ? `${base}；文件变更工具：${others.join('；')}` : base
})

async function loadBuiltinConfig() {
    const list = await $api.config.getConfigList()
    const map: Record<string, string> = {}
    for (const item of list ?? []) map[item.configKey] = item.configValue
    const numVal = (key: string, def: number) => {
        const n = Number(map[key])
        return Number.isFinite(n) && n > 0 ? n : def
    }
    const timeVal = (key: string, def: string) =>
        /^([01]\d|2[0-3]):[0-5]\d$/.test(map[key] ?? '') ? map[key] : def
    // 脚本执行工具确认等级：优先读 toolPermissions 中 per-tool confirmLevel（auto 不属工具级范围），未配置回退全局 opsScriptConfirmLevel
    const allLevels = ['safe', 'low', 'medium', 'high', 'critical', 'auto']
    const toolLevels = ['safe', 'low', 'medium', 'high', 'critical']
    const fallbackLevel = allLevels.includes(map['opsScriptConfirmLevel'] ?? '')
        ? map['opsScriptConfirmLevel']
        : 'low'
    let toolPerms: Record<string, any> = {}
    try {
        toolPerms = JSON.parse(map['toolPermissions'] || '{}')
    } catch {
        toolPerms = {}
    }
    const toolConfirmInfo = (name: string): { permission: string; level: string } => {
        const v = toolPerms[name]
        if (v && typeof v === 'object' && v.permission === 'ask' && toolLevels.includes(v.confirmLevel)) {
            return { permission: 'ask', level: v.confirmLevel }
        }
        // 未配置 / 直接执行 → 自动执行（等级字段保留兜底值仅作展示参考）
        return { permission: 'run', level: fallbackLevel }
    }
    const execInfo = toolConfirmInfo('remoteRunCommand')
    const localInfo = toolConfirmInfo('localRunCommand')
    // 其他内部确认工具（文件/本地变更）：仅列出配置了「每次询问」的
    const OTHER_CONFIRM_TOOLS = [
        'remoteWriteFile', 'remoteCreateFile', 'remoteEditFileByReplace',
        'remoteDeleteFile', 'remoteRegexReplaceFile', 'remoteUploadFile', 'remoteRestoreBackup',
        'localCreateFile', 'localSetFileContent', 'localEditFileByReplace', 'localRegexReplace',
        'localDeleteFile', 'localDeleteDirectory', 'localMoveFile'
    ]
    otherAskTools.value = OTHER_CONFIRM_TOOLS
        .map((name) => ({ name, ...toolConfirmInfo(name) }))
        .filter((t) => t.permission === 'ask')
        .map((t) => ({ name: t.name, level: t.level }))
    builtinConfig.value = {
        collectSec: numVal('opsCollectIntervalSec', 60),
        aggregateHourlySec: numVal('opsAggregateHourlyIntervalSec', 3600),
        aggregateDailySec: numVal('opsAggregateDailyIntervalSec', 86400),
        predictionSec: numVal('opsPredictionIntervalSec', 86400),
        reportDailyTime: timeVal('opsReportDailyTime', '00:05'),
        reportWeeklyTime: timeVal('opsReportWeeklyTime', '00:10'),
        reportMonthlyTime: timeVal('opsReportMonthlyTime', '00:15'),
        analyzeDebounceMin: numVal('opsAnalyzeDebounceMin', 30),
        analyzeConcurrency: numVal('opsAnalyzeConcurrency', 2),
        analyzePollSec: numVal('opsAnalyzePollIntervalSec', 300),
        smartAnalysis: map['opsAlertSmartAnalysis'] === 'true',
        alertAutoHandle: map['opsAlertAutoHandle'] !== 'false',
        scriptConfirmLevelExec: execInfo.level,
        scriptConfirmPermissionExec: execInfo.permission,
        scriptConfirmLevelLocal: localInfo.level,
        scriptConfirmPermissionLocal: localInfo.permission,
        alertCpuThreshold: numVal('opsAlertCpuThreshold', 90),
        alertMemoryThreshold: numVal('opsAlertMemoryThreshold', 85),
        alertDiskThreshold: numVal('opsAlertDiskThreshold', 85),
        alertSpikePercent: numVal('opsAlertSpikePercent', 300),
        alertOfflineFailCount: numVal('opsAlertOfflineFailCount', 3),
        dbCollectSec: numVal('opsDbCollectIntervalSec', 60),
        dbAggregateHourlySec: numVal('opsDbAggregateHourlyIntervalSec', 3600),
        dbAggregateDailySec: numVal('opsDbAggregateDailyIntervalSec', 86400),
        dbScanSec: numVal('opsDbScanIntervalSec', 3600),
    }
}

// 秒数 → 可读间隔文案（能整除时归约到更大单位）
function formatInterval(sec: number): string {
    if (sec % 86400 === 0) return `${sec / 86400} 天`
    if (sec % 3600 === 0) return `${sec / 3600} 小时`
    if (sec % 60 === 0) return `${sec / 60} 分钟`
    return `${sec} 秒`
}

// 内置任务周期展示文案，随配置实时变化
const builtinSchedules = computed<Record<string, string>>(() => ({
    b1: `每 ${formatInterval(builtinConfig.value.collectSec)}`,
    b2: `每 ${formatInterval(builtinConfig.value.aggregateHourlySec)} + 每 ${formatInterval(builtinConfig.value.aggregateDailySec)}`,
    b3: `每 ${formatInterval(builtinConfig.value.predictionSec)}`,
    b4: `日报 ${builtinConfig.value.reportDailyTime} / 周报 周一 ${builtinConfig.value.reportWeeklyTime} / 月报 每月 1 日 ${builtinConfig.value.reportMonthlyTime}`,
    b5: `${builtinConfig.value.smartAnalysis ? '智能分析已开启' : '智能分析已关闭'} · 每 ${formatInterval(builtinConfig.value.analyzePollSec)} 轮询 · 防抖 ${builtinConfig.value.analyzeDebounceMin} 分钟 · 并发 ${builtinConfig.value.analyzeConcurrency}`,
    b6: `每 ${formatInterval(builtinConfig.value.dbCollectSec)}`,
    b7: `每 ${formatInterval(builtinConfig.value.dbAggregateHourlySec)} + 每 ${formatInterval(builtinConfig.value.dbAggregateDailySec)}`,
    b8: `每 ${formatInterval(builtinConfig.value.dbScanSec)}`,
}))

// ─── 内置任务周期编辑 ───
type IntervalUnit = 'sec' | 'min' | 'hour' | 'day'

const UNIT_SECONDS: Record<IntervalUnit, number> = { sec: 1, min: 60, hour: 3600, day: 86400 }

interface IntervalEditField {
    cfgKey: 'collectSec' | 'aggregateHourlySec' | 'aggregateDailySec' | 'predictionSec' | 'dbCollectSec' | 'dbAggregateHourlySec' | 'dbAggregateDailySec' | 'dbScanSec' | 'analyzePollSec'
    configKey: string
    label: string
    minSec: number
    maxSec: number
    value: number
    unit: IntervalUnit
}

interface TimeEditField {
    cfgKey: 'reportDailyTime' | 'reportWeeklyTime' | 'reportMonthlyTime'
    configKey: string
    label: string
    value: string
}

interface CountEditField {
    cfgKey: 'analyzeDebounceMin' | 'analyzeConcurrency'
    configKey: string
    label: string
    min: number
    max: number
    value: number
}

const editingBuiltin = ref<BuiltinTask | null>(null)
const editIntervals = ref<IntervalEditField[]>([])
const editTimes = ref<TimeEditField[]>([])
const editCounts = ref<CountEditField[]>([])
const editSmartAnalysis = ref(false)
const editSaving = ref(false)

// 秒数拆成「数值 + 最大可整除单位」，便于编辑
function toIntervalValue(sec: number): { value: number; unit: IntervalUnit } {
    if (sec % 86400 === 0) return { value: sec / 86400, unit: 'day' }
    if (sec % 3600 === 0) return { value: sec / 3600, unit: 'hour' }
    if (sec % 60 === 0) return { value: sec / 60, unit: 'min' }
    return { value: sec, unit: 'sec' }
}

function openBuiltinEdit(t: BuiltinTask) {
    const cfg = builtinConfig.value
    editSmartAnalysis.value = cfg.smartAnalysis
    const interval = (
        cfgKey: IntervalEditField['cfgKey'],
        configKey: string,
        label: string,
        minSec: number,
        maxSec: number,
    ): IntervalEditField => ({ cfgKey, configKey, label, minSec, maxSec, ...toIntervalValue(cfg[cfgKey]) })
    editCounts.value = []
    if (t.id === 'b1') {
        editIntervals.value = [interval('collectSec', 'opsCollectIntervalSec', '采样间隔', 10, 3600)]
        editTimes.value = []
    } else if (t.id === 'b2') {
        editIntervals.value = [
            interval('aggregateHourlySec', 'opsAggregateHourlyIntervalSec', '小时级聚合间隔', 300, 86400),
            interval('aggregateDailySec', 'opsAggregateDailyIntervalSec', '日级聚合间隔', 3600, 604800),
        ]
        editTimes.value = []
    } else if (t.id === 'b3') {
        editIntervals.value = [interval('predictionSec', 'opsPredictionIntervalSec', '预测间隔', 3600, 604800)]
        editTimes.value = []
    } else if (t.id === 'b5') {
        editIntervals.value = [interval('analyzePollSec', 'opsAnalyzePollIntervalSec', '轮询间隔', 60, 3600)]
        editTimes.value = []
        editCounts.value = [
            { cfgKey: 'analyzeDebounceMin', configKey: 'opsAnalyzeDebounceMin', label: '防抖窗口（分钟）', min: 1, max: 10080, value: cfg.analyzeDebounceMin },
            { cfgKey: 'analyzeConcurrency', configKey: 'opsAnalyzeConcurrency', label: '并发上限', min: 1, max: 50, value: cfg.analyzeConcurrency },
        ]
    } else if (t.id === 'b6') {
        editIntervals.value = [interval('dbCollectSec', 'opsDbCollectIntervalSec', '采样间隔', 10, 3600)]
        editTimes.value = []
    } else if (t.id === 'b7') {
        editIntervals.value = [
            interval('dbAggregateHourlySec', 'opsDbAggregateHourlyIntervalSec', '小时级聚合间隔', 300, 86400),
            interval('dbAggregateDailySec', 'opsDbAggregateDailyIntervalSec', '日级聚合间隔', 3600, 604800),
        ]
        editTimes.value = []
    } else if (t.id === 'b8') {
        editIntervals.value = [interval('dbScanSec', 'opsDbScanIntervalSec', '巡检间隔', 300, 86400)]
        editTimes.value = []
    } else {
        editIntervals.value = []
        editTimes.value = [
            { cfgKey: 'reportDailyTime', configKey: 'opsReportDailyTime', label: '日报生成时刻', value: cfg.reportDailyTime },
            { cfgKey: 'reportWeeklyTime', configKey: 'opsReportWeeklyTime', label: '周报生成时刻（周一）', value: cfg.reportWeeklyTime },
            { cfgKey: 'reportMonthlyTime', configKey: 'opsReportMonthlyTime', label: '月报生成时刻（每月 1 日）', value: cfg.reportMonthlyTime },
        ]
    }
    editingBuiltin.value = t
}

async function submitBuiltinEdit() {
    const t = editingBuiltin.value
    if (!t || editSaving.value) return
    const payload: Record<string, string> = {}
    for (const f of editIntervals.value) {
        const total = f.value * UNIT_SECONDS[f.unit]
        if (!Number.isFinite(total) || total < f.minSec || total > f.maxSec) {
            ElMessage.warning(`${f.label}需在 ${formatInterval(f.minSec)} – ${formatInterval(f.maxSec)} 之间`)
            return
        }
        payload[f.configKey] = String(total)
    }
    for (const f of editTimes.value) {
        if (!/^([01]\d|2[0-3]):[0-5]\d$/.test(f.value)) {
            ElMessage.warning(`${f.label}格式应为 HH:mm（24 小时制）`)
            return
        }
        payload[f.configKey] = f.value
    }
    for (const f of editCounts.value) {
        if (!Number.isInteger(f.value) || f.value < f.min || f.value > f.max) {
            ElMessage.warning(`${f.label}需在 ${f.min} – ${f.max} 之间`)
            return
        }
        payload[f.configKey] = String(f.value)
    }
    if (t.id === 'b5') payload.opsAlertSmartAnalysis = String(editSmartAnalysis.value)
    editSaving.value = true
    try {
        await $api.config.updateSystemConfig(payload)
        // 写库成功后同步本地展示值
        for (const f of editIntervals.value) builtinConfig.value[f.cfgKey] = f.value * UNIT_SECONDS[f.unit]
        for (const f of editTimes.value) builtinConfig.value[f.cfgKey] = f.value
        for (const f of editCounts.value) builtinConfig.value[f.cfgKey] = f.value
        if (t.id === 'b5') builtinConfig.value.smartAnalysis = editSmartAnalysis.value
        editingBuiltin.value = null
        ElMessage.success('周期已更新，保存后立即生效')
    } catch {
        ElMessage.error('周期保存失败，请重试')
    } finally {
        editSaving.value = false
    }
}

async function submitAdd() {
    if (!form.value.name.trim() || !form.value.cronExpression.trim() || !form.value.taskContent.trim()) {
        ElMessage.warning('请填写任务名称、执行周期与任务内容')
        return
    }
    if (form.value.taskType === 'script') {
        if (!form.value.scriptContent.trim() || !form.value.matchValue.trim()) {
            ElMessage.warning('请填写脚本内容与脚本输出匹配值')
            return
        }
    }
    try {
        await store.add({ ...form.value })
        modalOpen.value = false
        form.value = emptyForm()
    } catch {
    /* 保存失败保持弹窗 */
    }
}

async function removeTask(t: ScheduleTask) {
    try {
        await ElMessageBox.confirm(
            `确定删除任务「${t.name}」吗？此操作不可恢复。`,
            '删除确认',
            { type: 'warning', confirmButtonText: '删除', cancelButtonText: '取消' },
        )
    } catch {
        return // 用户取消
    }
    try {
        await store.remove(t.id)
    } catch {
    /* ignore */
    }
}
</script>

<template>
  <div>
    <PageHeader
      eyebrow="// schedule"
      title="自动化"
      subtitle="Cron 驱动的远程服务器周期巡检与自动化任务，异常服务自动写入告警"
    >
      <template #actions>
        <span class="ops-mono-tag ops-text-faint">共 {{ store.tasks.length }} 项</span>
        <button class="ops-btn-primary header-btn" @click="modalOpen = true">
          <Plus :size="14" />
          添加自动化
        </button>
      </template>
    </PageHeader>

    <!-- tab 切换：任务管理 / 自动化流程（自动化流程仅高级开放） -->
    <div class="tab-bar">
      <button
        class="tab-btn"
        :class="{ 'tab-btn--active': activeTab === 'tasks' }"
        @click="activeTab = 'tasks'"
      >
        <CalendarClock :size="14" />
        任务管理
      </button>
      <button
        v-if="isAdvanced"
        class="tab-btn"
        :class="{ 'tab-btn--active': activeTab === 'flow' }"
        @click="activeTab = 'flow'"
      >
        <Zap :size="14" />
        自动化流程
      </button>
    </div>

    <template v-if="activeTab === 'tasks'">
    <!-- 系统内置任务：周期可编辑，点击查看详情（采集/聚合/告警/扫描引擎仅高级运行） -->
    <div v-if="isAdvanced" class="tpl-section builtin-section">
      <div class="tpl-head">
        <Cog :size="14" class="ops-tone-accent" />
        <span class="tpl-title">系统内置任务</span>
        <span class="ops-mono-tag ops-text-faint">系统级周期任务，周期可编辑，保存后立即生效</span>
      </div>
      <div class="tpl-grid tpl-grid--builtin">
        <div
          v-for="t in builtinTasks"
          :key="t.id"
          class="tpl-card tpl-card--builtin"
          @click="detailTask = t"
        >
          <div class="builtin-head">
            <span class="tpl-icon">
              <component :is="t.icon" :size="16" :stroke-width="1.75" />
            </span>
            <span class="tpl-name" :title="t.name">{{ t.name }}</span>
            <span class="builtin-tag">内置</span>
          </div>
          <p class="builtin-schedule" :title="builtinSchedules[t.id]">
            <Clock :size="12" :stroke-width="2" class="builtin-schedule-icon" />
            <span class="builtin-schedule-text">{{ builtinSchedules[t.id] }}</span>
          </p>
          <p class="builtin-desc" :title="t.description">{{ t.description }}</p>
          <div class="builtin-actions">
            <button
              v-if="t.editable !== false"
              type="button"
              class="builtin-action"
              title="编辑执行周期"
              @click.stop="openBuiltinEdit(t)"
            >
              <Pencil :size="12" />
              编辑周期
            </button>
            <button
              type="button"
              class="builtin-action"
              title="查看任务详情"
              @click.stop="detailTask = t"
            >
              <Eye :size="12" />
              详情
            </button>
          </div>
        </div>
      </div>
    </div>

    <!-- 空状态：尚无自动化任务 -->
    <div v-if="!store.tasks.length" class="ops-card empty-hero">
      <CalendarClock :size="44" :stroke-width="1.25" class="empty-hero-icon" />
      <p class="empty-hero-text">开启你的第一个自动化任务吧</p>
      <button class="ops-btn-primary header-btn" @click="modalOpen = true">
        <Plus :size="14" />
        添加自动化
      </button>
    </div>

    <template v-else>
      <!-- 过滤栏 -->
      <div class="ops-card filter-bar">
        <div class="search-box">
          <Search :size="14" class="search-icon" />
          <input
            v-model="store.keyword"
            class="ops-input ops-mono search-input"
            placeholder="搜索任务名 / 内容 / Cron…"
          />
        </div>
      </div>

      <!-- 任务表格 -->
      <div class="ops-card table-card">
        <table class="task-table">
          <thead>
            <tr>
              <th class="ops-mono-tag">任务</th>
              <th class="ops-mono-tag">Cron</th>
              <th class="ops-mono-tag">巡检目标</th>
              <th class="ops-mono-tag">任务内容</th>
              <th class="ops-mono-tag">最近执行</th>
              <th class="ops-mono-tag">创建时间</th>
              <th class="ops-mono-tag th-right">操作</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="t in store.filtered" :key="t.id" class="task-row">
              <td>
                <div class="name-cell">
                  <CalendarClock :size="14" class="ops-tone-accent" />
                  <div>
                    <div class="task-name">
                      {{ t.name }}
                      <span v-if="t.taskType === 'script'" class="task-type-tag">脚本</span>
                    </div>
                    <div class="task-desc">{{ t.description }}</div>
                  </div>
                </div>
              </td>
              <td class="ops-mono cron-cell">{{ t.cronExpression }}</td>
              <td class="cell-nowrap cell-soft" :title="targetLabel(t)">{{ targetLabel(t) }}</td>
              <td class="content-cell">
                <span class="content-text">{{ t.taskContent }}</span>
              </td>
              <td class="ops-mono cell-nowrap cell-soft">
                {{ t.lastRunAt ? formatTime(t.lastRunAt) : '未执行' }}
              </td>
              <td class="ops-mono cell-nowrap cell-soft">{{ formatFullTime(t.createdAt) }}</td>
              <td class="td-right">
                <button class="icon-btn icon-btn--danger" title="删除" @click="removeTask(t)">
                  <Trash2 :size="14" />
                </button>
              </td>
            </tr>
          </tbody>
        </table>
        <div v-if="!store.filtered.length" class="empty-row">
          无匹配的自动化任务
        </div>
        <div class="table-foot">
          <span>显示 {{ store.filtered.length }} / {{ store.tasks.length }} 项</span>
          <span class="ops-mono-tag">cron → 巡检会话</span>
        </div>
      </div>
    </template>

    <!-- 自动化任务模版 -->
    <div class="tpl-section">
      <div class="tpl-head">
        <Zap :size="14" class="ops-tone-warn" />
        <span class="tpl-title">自动化任务模版</span>
        <span class="ops-mono-tag ops-text-faint">一键创建快速运维任务</span>
      </div>
      <div class="tpl-grid">
        <button
          v-for="t in templates"
          :key="t.id"
          class="tpl-card"
          :title="`Cron: ${t.cronExpression}`"
          @click="applyTemplate(t)"
        >
          <span class="tpl-icon">
            <component :is="t.icon" :size="16" :stroke-width="1.75" />
          </span>
          <span class="tpl-meta">
            <span class="tpl-name">{{ t.name }}</span>
            <span class="tpl-desc">{{ t.description }}</span>
          </span>
        </button>
      </div>
    </div>
    </template>

    <!-- 自动化流程：并行采集 + 顺序处置的全流程闭环（仅高级开放） -->
    <template v-if="activeTab === 'flow' && isAdvanced">
      <!-- 全景流程条 -->
      <div class="ops-card flow-card">
        <div class="flow-hero">
          <p class="flow-hero-title">全流程自动化运维闭环</p>
          <p class="flow-hero-sub">
            自动扫描 / 服务器指标采集 / 数据库指标采集三路并行汇聚 → 隐患识别 → 故障定位 → 自动修复 → 生成完整报告，环环相扣，全程无需人工干预
          </p>
        </div>
        <div class="pipeline-board">
          <!-- 并行采集层：自动扫描 / 服务器指标采集 / 数据库指标采集三路并行，无先后顺序 -->
          <div class="pipeline-tier-label">
            <span class="pipeline-no">01</span>
            并行采集 · 三路同时进行，无先后顺序
          </div>
          <div class="pipeline-sources">
            <div v-for="(s, i) in pipelineSources" :key="s.id" class="pipeline-node">
              <span class="flow-icon">
                <component :is="s.icon" :size="18" :stroke-width="1.75" />
              </span>
              <span class="pipeline-no">1.{{ i + 1 }}</span>
              <span class="flow-title">{{ s.title }}</span>
              <span class="flow-desc">{{ s.tagline }}</span>
              <div class="pipeline-subs">
                <span v-for="(sub, si) in s.substeps" :key="si" class="pipeline-sub">{{ sub }}</span>
              </div>
            </div>
          </div>

          <!-- 汇聚：并行采集统一写入告警，进入顺序处置 -->
          <div class="pipeline-converge">
            <span class="pipeline-converge-label">{{ pipelineConvergeLabel }}</span>
            <ArrowDown :size="16" class="flow-arrow" />
          </div>

          <!-- 顺序处置层：隐患识别 → 故障定位 → 自动修复 → 生成完整报告 -->
          <div class="pipeline-tier-label">
            <span class="pipeline-no">02</span>
            顺序处置 · 环环相扣
          </div>
          <div class="pipeline-seq">
            <template v-for="(s, i) in pipelineStages" :key="s.id">
              <div class="pipeline-node">
                <span class="flow-icon">
                  <component :is="s.icon" :size="18" :stroke-width="1.75" />
                </span>
                <span class="pipeline-no">0{{ i + 2 }}</span>
                <span class="flow-title">{{ s.title }}</span>
                <span
                  v-if="s.id === 'fix' && !builtinConfig.alertAutoHandle"
                  class="flow-badge flow-badge--off"
                >已关闭</span>
                <span class="flow-desc">{{ s.tagline }}</span>
                <div class="pipeline-subs">
                  <span v-for="(sub, si) in s.substeps" :key="si" class="pipeline-sub">{{ sub }}</span>
                </div>
              </div>
              <div v-if="i < pipelineStages.length - 1" class="pipeline-link">
                <span class="pipeline-link-label">{{ pipelineLinks[i] }}</span>
                <ArrowRight :size="18" class="flow-arrow" />
              </div>
            </template>
          </div>
        </div>
        <div class="pipeline-loop">
          <Repeat :size="13" class="ops-tone-accent" />
          <span>复扫验证：修复后自动重新扫描，隐患消除即标记已解决，结果回流形成完整闭环</span>
        </div>
      </div>

      <!-- 各环节能力详情（纯文字描述）：1.x 为并行采集环节，2 起为顺序环节 -->
      <div class="ops-card flow-text-card">
        <p v-for="(s, i) in pipelineSources" :key="s.id" class="stage-text">
          <span class="stage-text-title">1.{{ i + 1 }} {{ s.title }}（并行）</span>
          <span class="stage-text-body">{{ s.tagline }}。{{ s.points.join('；') }}。</span>
        </p>
        <p v-for="(s, i) in pipelineStages" :key="s.id" class="stage-text">
          <span class="stage-text-title">{{ i + 2 }}. {{ s.title }}</span>
          <span class="stage-text-body">{{ s.tagline }}。{{ s.points.join('；') }}。</span>
        </p>
      </div>

      <!-- 风险分级体系：危险等级有哪些、如何定义 -->
      <div class="ops-card flow-card risk-card">
        <div class="alert-lifecycle-head">
          <ShieldAlert :size="14" class="ops-tone-warn" />
          <span class="flow-title">风险分级体系</span>
          <span class="flow-desc">自动化流程中的危险等级有哪些，以及各自如何定义</span>
        </div>

        <!-- 扫描隐患分级（三级） -->
        <div class="risk-block">
          <div class="risk-block-title">
            扫描隐患分级
            <span class="ops-mono-tag ops-text-faint">隐患识别阶段 · 三级</span>
          </div>
          <div class="risk-level-grid">
            <div
              v-for="r in scanRiskLevels"
              :key="'scan-' + r.level"
              class="risk-level-item"
              :class="`risk-level-item--${r.tone}`"
            >
              <div class="risk-level-head">
                <span class="ops-mono risk-level-tag">{{ r.level }}</span>
                <span class="risk-level-name">{{ r.name }}</span>
              </div>
              <p class="risk-level-def">{{ r.definition }}</p>
              <p class="risk-level-control">{{ r.control }}</p>
            </div>
          </div>
        </div>

        <!-- 命令执行风险分级（五级） -->
        <div class="risk-block">
          <div class="risk-block-title">
            命令执行风险分级
            <span class="ops-mono-tag ops-text-faint">自动修复阶段 · 五级</span>
          </div>
          <div class="risk-level-grid risk-level-grid--five">
            <div
              v-for="r in commandRiskLevels"
              :key="'cmd-' + r.level"
              class="risk-level-item"
              :class="`risk-level-item--${r.tone}`"
            >
              <div class="risk-level-head">
                <span class="ops-mono risk-level-tag">{{ r.level }}</span>
                <span class="risk-level-name">{{ r.name }}</span>
              </div>
              <p class="risk-level-def">{{ r.definition }}</p>
              <p class="risk-level-control">{{ r.control }}</p>
            </div>
          </div>
        </div>

        <p class="flow-note">
          风险判定：low 档 LLM 语义判定五级风险（无本地正则拦截）；模型不可用或输出异常时按高风险处理并需人工确认。脚本执行确认等级在「设置 → 工具权限」中按工具独立配置（未配置回退全局阈值，默认 low）：<strong class="ops-tone-warn">{{ confirmLevelText }}</strong>；无人值守自动化流程中 critical 命令直接拒绝执行，其余按阈值自动放行。每条命令全程审计留痕。
        </p>
      </div>

      <!-- 实时扫描与巡检任务（动态数据） -->
      <div class="ops-card flow-card flow-tasks-card">
        <div class="flow-stage">
          <div class="flow-stage-head">
            <CalendarClock :size="14" class="ops-tone-accent" />
            <span class="flow-title">当前在跑的扫描与巡检任务</span>
            <span class="flow-desc">内置引擎任务 + Cron 自定义任务，共 {{ flowTaskItems.length }} 项</span>
          </div>
          <div class="flow-stage-grid">
            <div v-for="t in flowTaskItems" :key="t.id" class="flow-node flow-node--task">
              <span class="flow-icon flow-icon--sm">
                <component :is="t.icon" :size="14" :stroke-width="1.75" />
              </span>
              <span class="flow-title flow-title--sm">{{ t.name }}</span>
              <span class="ops-mono flow-task-cron">{{ t.schedule }}</span>
            </div>
          </div>
        </div>
        <div class="safety-row">
          <span v-for="(p, i) in safetyPrinciples" :key="i" class="safety-item">
            <component :is="p.icon" :size="13" class="ops-tone-accent" />
            {{ p.text }}
          </span>
        </div>
        <p class="flow-note">
          系统按周期与规则自动扫描服务器，命中即生成隐患并分级聚合为告警；告警由 LLM 智能体接管，多步推理定位根因后在风险管控下自动修复，修复结果经复扫验证回流，最终沉淀为完整的巡检分析报告与周期报表——从发现到报告，全程无需人工干预。
        </p>
      </div>

      <!-- 告警产生与智能体消费 -->
      <div class="ops-card flow-card alert-lifecycle-card">
        <div class="alert-lifecycle-head">
          <BellRing :size="14" class="ops-tone-warn" />
          <span class="flow-title">告警产生与智能体消费</span>
          <span class="flow-desc">哪些情况会新增告警，以及 LLM 智能体何时接管排查</span>
        </div>

        <!-- 新增告警的情况 -->
        <div class="alert-block">
          <div class="alert-block-title">新增告警的情况</div>
          <div class="alert-src-grid">
            <div class="alert-src-item">
              <span class="ops-mono alert-src-no">01</span>
              <span>阈值越限：CPU（≥{{ builtinConfig.alertCpuThreshold }}%）、内存（≥{{ builtinConfig.alertMemoryThreshold }}%）超阈值写 critical，磁盘（≥{{ builtinConfig.alertDiskThreshold }}%）超阈值写 warning</span>
            </div>
            <div class="alert-src-item">
              <span class="ops-mono alert-src-no">02</span>
              <span>速率突增：网络上传 / 下载、磁盘读 / 写速率相对基线涨幅超 {{ builtinConfig.alertSpikePercent }}%</span>
            </div>
            <div class="alert-src-item">
              <span class="ops-mono alert-src-no">03</span>
              <span>主机失联：健康检查连续 {{ builtinConfig.alertOfflineFailCount }} 次失败判定离线，连通恢复后自动解除</span>
            </div>
            <div class="alert-src-item">
              <span class="ops-mono alert-src-no">04</span>
              <span>服务 / 容器异常：服务停止、状态异常、频繁变更（critical / warning）</span>
            </div>
            <div class="alert-src-item">
              <span class="ops-mono alert-src-no">05</span>
              <span>自动扫描命中：安全基线、故障征兆、异常隐患命中，整轮聚合为一条告警</span>
            </div>
            <div class="alert-src-item">
              <span class="ops-mono alert-src-no">06</span>
              <span>容量预测预警：磁盘容量预测将耗尽时提前预警，防患于未然</span>
            </div>
            <div class="alert-src-item">
              <span class="ops-mono alert-src-no">07</span>
              <span>巡检发现异常：Cron 巡检发现服务异常、证书到期等</span>
            </div>
            <div class="alert-src-item">
              <span class="ops-mono alert-src-no">08</span>
              <span>网络质量：网络延迟、丢包率超阈值</span>
            </div>
            <div class="alert-src-item">
              <span class="ops-mono alert-src-no">09</span>
              <span>端口 / 进程存活：关键端口未监听、关键进程消失即告警</span>
            </div>
            <div class="alert-src-item">
              <span class="ops-mono alert-src-no">10</span>
              <span>磁盘 inode 使用率：inode 耗尽导致无法写入，属常见监控盲区</span>
            </div>
            <div class="alert-src-item">
              <span class="ops-mono alert-src-no">11</span>
              <span>负载 / 核数比持续过高：自动扫描命中告警</span>
            </div>
            <div class="alert-src-item">
              <span class="ops-mono alert-src-no">12</span>
              <span>安全类：登录失败突增、高危端口新增开放、关键文件权限变更</span>
            </div>
            <div class="alert-src-item">
              <span class="ops-mono alert-src-no">13</span>
              <span>任务执行失败：自动扫描任务执行失败即告警，恢复后自动解除</span>
            </div>
            <div class="alert-src-item">
              <span class="ops-mono alert-src-no">14</span>
              <span>数据源告警：连接使用率、慢查询、死锁、主从延迟、回滚率越限，探测连续失败判定数据源失联，恢复自动解除</span>
            </div>
          </div>
        </div>

        <!-- 告警被智能体消费的时机 -->
        <div class="alert-block">
          <div class="alert-block-title">告警被智能体消费的时机</div>
          <div class="consume-steps">
            <div class="consume-step">
              <span class="consume-step-no">1</span>
              <span>新告警写入即进入待排查队列（pending），等待智能体拾取</span>
            </div>
            <div class="consume-step">
              <span class="consume-step-no">2</span>
              <span>后台轮询每 5 分钟扫描待排查告警，逐条拾取（非即时触发）</span>
            </div>
            <div class="consume-step">
              <span class="consume-step-no">3</span>
              <span>防抖去重：同服务器同指标 {{ builtinConfig.analyzeDebounceMin }} 分钟内已排查 → 跳过，避免重复消费</span>
            </div>
            <div class="consume-step">
              <span class="consume-step-no">4</span>
              <span>并发受限：同时最多 {{ builtinConfig.analyzeConcurrency }} 条在排查，其余排队等待</span>
            </div>
            <div class="consume-step">
              <span class="consume-step-no">5</span>
              <span>执行排查：置 analyzing 后驱动 agent-auto 智能体，ReAct 多步推理收集证据</span>
            </div>
            <div class="consume-step">
              <span class="consume-step-no">6</span>
              <span>超时熔断：仅分析 30 分钟、自动修复 60 分钟，超时终止并标记失败</span>
            </div>
            <div class="consume-step">
              <span class="consume-step-no">7</span>
              <span>结论回写：排查结果自动回写告警详情（done），前端实时刷新</span>
            </div>
            <div class="consume-step">
              <span class="consume-step-no">8</span>
              <span>重启恢复：应用重启后被中断的排查标记失败，待排查告警继续拾取</span>
            </div>
            <div class="consume-step">
              <span class="consume-step-no">9</span>
              <span>通知先行：告警写入即分发通知（桌面 / 微信等渠道），与智能体排查并行不互等</span>
            </div>
          </div>
        </div>
      </div>
    </template>

    <!-- 新增弹窗 -->
    <Modal :open="modalOpen" title="新增自动化任务" width="560px" @close="modalOpen = false">
      <div class="form-stack">
        <div>
          <label class="ops-mono-tag form-label">任务名称</label>
          <input v-model="form.name" class="ops-input ops-mono form-input" placeholder="凌晨服务巡检" />
        </div>
        <div>
          <label class="ops-mono-tag form-label">巡检对象类型</label>
          <el-radio-group v-model="form.targetType" @change="form.targetIds = []">
            <el-radio-button value="server">服务器</el-radio-button>
            <el-radio-button value="database">数据库</el-radio-button>
          </el-radio-group>
        </div>
        <div>
          <label class="ops-mono-tag form-label">巡检目标</label>
          <el-select
            v-if="form.targetType === 'server'"
            v-model="form.targetIds"
            multiple
            filterable
            collapse-tags
            collapse-tags-tooltip
            placeholder="全部服务器（不选即巡检全部）"
            style="width: 100%"
          >
            <el-option
              v-for="s in serversStore.servers"
              :key="s.id"
              :label="`${s.name}（${s.ip}）`"
              :value="s.id"
            />
          </el-select>
          <el-select
            v-else
            v-model="form.targetIds"
            multiple
            filterable
            collapse-tags
            collapse-tags-tooltip
            placeholder="全部数据库（不选即巡检全部）"
            style="width: 100%"
          >
            <el-option
              v-for="d in datasourcesStore.datasources"
              :key="d.id"
              :label="`${d.name}（${d.dbType} ${d.host}:${d.port}）`"
              :value="d.id"
            />
          </el-select>
        </div>
        <div>
          <label class="ops-mono-tag form-label">执行周期</label>
          <CronPicker v-model="form.cronExpression" />
        </div>
        <div>
          <label class="ops-mono-tag form-label">描述</label>
          <input v-model="form.description" class="ops-input ops-mono form-input" placeholder="每日 03:00 巡检生产服务器核心服务" />
        </div>
        <div>
          <label class="ops-mono-tag form-label">任务内容（巡检指令）</label>
          <textarea
            v-model="form.taskContent"
            class="ops-input ops-mono form-input form-textarea"
            placeholder="巡检「生产」标签服务器的 nginx、postgresql、redis 服务状态，发现异常写入告警"
          />
        </div>
        <div>
          <label class="ops-mono-tag form-label">任务类型</label>
          <el-checkbox
            :model-value="form.taskType === 'script'"
            @change="(v: boolean) => (form.taskType = v ? 'script' : 'dialog')"
          >
            脚本任务（先执行脚本，输出命中匹配值才触发巡检）
          </el-checkbox>
        </div>
        <div v-if="form.taskType === 'script'">
          <label class="ops-mono-tag form-label">脚本内容</label>
          <textarea
            v-model="form.scriptContent"
            class="ops-input ops-mono form-input form-textarea"
            placeholder="触发前在本机执行的脚本，如：ping -n 1 127.0.0.1 >nul && echo OK"
          />
        </div>
        <div v-if="form.taskType === 'script'">
          <label class="ops-mono-tag form-label">脚本输出匹配值</label>
          <input
            v-model="form.matchValue"
            class="ops-input ops-mono form-input"
            placeholder="脚本执行结果包含该字符串即触发，如 OK"
          />
        </div>
        <div class="form-tip">
          <CalendarClock :size="13" class="tip-icon" />
          对话任务到周期触发时会创建巡检会话并绑定所选目标，运维智能体仅能操作绑定的服务器或数据库（不选目标即绑定当前全部）；脚本任务会先在本机执行脚本，执行结果包含匹配值才触发巡检。发现异常会自动写入告警并排查原因。
        </div>
        <div class="form-actions">
          <button class="ops-btn-ghost header-btn" @click="modalOpen = false">取消</button>
          <button class="ops-btn-primary header-btn" @click="submitAdd">保存</button>
        </div>
      </div>
    </Modal>

    <!-- 系统内置任务详情弹窗 -->
    <Modal :open="!!detailTask" :title="detailTask?.name ?? '任务详情'" width="480px" @close="detailTask = null">
      <div v-if="detailTask" class="detail-stack">
        <div class="detail-row">
          <span class="ops-mono-tag detail-label">执行周期</span>
          <span class="detail-value">{{ builtinSchedules[detailTask.id] }}</span>
        </div>
        <div class="detail-row">
          <span class="ops-mono-tag detail-label">任务说明</span>
          <span class="detail-value">{{ detailTask.description }}</span>
        </div>
        <div class="detail-row">
          <span class="ops-mono-tag detail-label">工作方式</span>
          <span class="detail-value">{{ detailTask.detail }}</span>
        </div>
        <div class="form-tip">
          <Lock :size="13" class="tip-icon" />
          {{ detailTask.editable === false
            ? '系统内置任务由后端引擎驱动，不可删除；该任务周期为后端固定值，暂不支持在页面调整。'
            : '系统内置任务由后端引擎驱动，不可删除；执行周期可通过卡片上的「编辑」调整，保存后立即生效。' }}
        </div>
      </div>
    </Modal>

    <!-- 系统内置任务周期编辑弹窗 -->
    <Modal
      :open="!!editingBuiltin"
      :title="editingBuiltin ? `编辑周期 · ${editingBuiltin.name}` : '编辑周期'"
      width="480px"
      @close="editingBuiltin = null"
    >
      <div class="form-stack">
        <div v-for="f in editIntervals" :key="f.cfgKey">
          <label class="ops-mono-tag form-label">
            {{ f.label }}（{{ formatInterval(f.minSec) }} – {{ formatInterval(f.maxSec) }}）
          </label>
          <div class="interval-row">
            <el-input-number v-model="f.value" :min="1" :step="1" style="flex: 1" />
            <el-select v-model="f.unit" style="width: 96px">
              <el-option label="秒" value="sec" />
              <el-option label="分钟" value="min" />
              <el-option label="小时" value="hour" />
              <el-option label="天" value="day" />
            </el-select>
          </div>
        </div>
        <div v-for="f in editTimes" :key="f.cfgKey">
          <label class="ops-mono-tag form-label">{{ f.label }}</label>
          <el-time-picker
            v-model="f.value"
            format="HH:mm"
            value-format="HH:mm"
            :clearable="false"
            placeholder="选择时刻"
            style="width: 100%"
          />
        </div>
        <div v-for="f in editCounts" :key="f.cfgKey">
          <label class="ops-mono-tag form-label">{{ f.label }}（{{ f.min }} – {{ f.max }}）</label>
          <el-input-number v-model="f.value" :min="f.min" :max="f.max" :step="1" style="width: 100%" />
        </div>
        <div v-if="editingBuiltin?.id === 'b5'" class="smart-analysis-toggle">
          <div>
            <div class="form-label">智能分析</div>
            <div class="form-hint">开启后，待排查告警会交由运维智能体分析</div>
          </div>
          <el-switch v-model="editSmartAnalysis" />
        </div>
        <div class="form-tip">
          <Cog :size="13" class="tip-icon" />
          周期保存后写入系统配置并立即生效，无需重启应用。
        </div>
        <div class="form-actions">
          <button class="ops-btn-ghost header-btn" @click="editingBuiltin = null">取消</button>
          <button class="ops-btn-primary header-btn" :disabled="editSaving" @click="submitBuiltinEdit">
            {{ editSaving ? '保存中…' : '保存' }}
          </button>
        </div>
      </div>
    </Modal>
  </div>
</template>

<style scoped lang="scss">
.tab-bar {
  display: flex;
  gap: 4px;
  margin-bottom: 16px;
  border-bottom: 1px solid var(--app-line-dark);
}

.tab-btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  border: none;
  border-bottom: 2px solid transparent;
  background: transparent;
  padding: 8px 14px;
  font-size: 13px;
  color: var(--app-text-tertiary);
  cursor: pointer;
  transition: color 0.2s, border-color 0.2s;

  &:hover {
    color: var(--app-text);
  }

  &--active {
    border-bottom-color: var(--app-accent);
    color: var(--app-accent);
    font-weight: 500;
  }
}

.flow-card {
  padding: 40px 24px 28px;
}

.flow-hero {
  margin-bottom: 28px;
  text-align: center;
}

.flow-hero-title {
  margin: 0;
  font-size: 18px;
  font-weight: 600;
  color: var(--app-text);
}

.flow-hero-sub {
  margin: 8px auto 0;
  max-width: 640px;
  font-size: 13px;
  line-height: 1.7;
  color: var(--app-text-secondary);
}

.pipeline-board {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.pipeline-tier-label {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  font-size: 12px;
  letter-spacing: 0.06em;
  color: var(--app-text-tertiary);
}

.pipeline-sources {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 12px;
  width: 100%;
  max-width: 920px;
  margin: 0 auto;

  .pipeline-node {
    max-width: none;
  }

  @media (max-width: 900px) {
    grid-template-columns: 1fr;
  }
}

.pipeline-converge {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 2px;
  color: var(--app-accent);
}

.pipeline-converge-label {
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.pipeline-seq {
  display: flex;
  align-items: stretch;
  justify-content: center;
  gap: 12px;

  @media (max-width: 900px) {
    flex-direction: column;
    align-items: center;

    .flow-arrow {
      transform: rotate(90deg);
    }
  }
}

.pipeline-node {
  display: flex;
  flex: 1;
  max-width: 200px;
  flex-direction: column;
  align-items: center;
  gap: 6px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-white);
  padding: 20px 14px;
  text-align: center;

  @media (max-width: 900px) {
    width: 100%;
    max-width: none;
  }
}

.pipeline-no {
  font-size: 12px;
  font-weight: 600;
  letter-spacing: 0.12em;
  color: var(--app-accent);
}

.pipeline-subs {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: 4px;
  margin-top: 4px;
  border-top: 1px solid var(--app-line);
  padding-top: 10px;
}

.pipeline-sub {
  border: 1px solid rgba(var(--app-accent-rgb), 0.25);
  border-radius: var(--app-radius-xs);
  background: rgba(var(--app-accent-rgb), 0.06);
  padding: 2px 6px;
  font-size: 12px;
  line-height: 1.5;
  color: var(--app-text-secondary);
}

.pipeline-link {
  display: flex;
  flex-shrink: 0;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 4px;
}

.pipeline-link-label {
  max-width: 72px;
  font-size: 12px;
  line-height: 1.4;
  text-align: center;
  color: var(--app-text-tertiary);
}

.pipeline-loop {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  margin-top: 20px;
  border-top: 1px dashed var(--app-line);
  padding-top: 16px;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.flow-text-card {
  display: flex;
  flex-direction: column;
  gap: 14px;
  margin: 16px 0;
  padding: 20px 24px;
}

.stage-text {
  margin: 0;
  font-size: 13px;
  line-height: 1.9;
}

.stage-text-title {
  margin-right: 8px;
  font-weight: 600;
  color: var(--app-accent);
}

.stage-text-body {
  color: var(--app-text-secondary);
}

.flow-tasks-card {
  padding: 20px 24px 24px;

  .flow-stage {
    max-width: none;
    border: none;
    padding: 0;
  }

  .flow-stage-grid {
    grid-template-columns: repeat(auto-fill, minmax(200px, 1fr));
  }
}

.safety-row {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: 10px 20px;
  margin-top: 16px;
  border-top: 1px solid var(--app-line);
  padding-top: 14px;
}

.safety-item {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.flow-node {
  display: flex;
  flex: 1;
  max-width: 220px;
  flex-direction: column;
  align-items: center;
  gap: 8px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-white);
  padding: 20px 16px;
  text-align: center;

  @media (max-width: 900px) {
    width: 100%;
    max-width: none;
  }
}

.flow-stage {
  display: flex;
  flex: 2;
  max-width: 460px;
  flex-direction: column;
  gap: 10px;
  border: 1px dashed var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  padding: 12px;

  @media (max-width: 900px) {
    width: 100%;
    max-width: none;
  }
}

.flow-stage-head {
  display: flex;
  align-items: center;
  gap: 6px;
}

.flow-stage-grid {
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 8px;

  @media (max-width: 560px) {
    grid-template-columns: 1fr;
  }
}

.flow-node--task {
  max-width: none;
  gap: 6px;
  padding: 10px 12px;
}

.flow-icon--sm {
  width: 28px;
  height: 28px;
}

.flow-title--sm {
  font-size: 12px;
}

.flow-task-cron {
  flex-shrink: 0;
  margin-left: auto;
  font-size: 12px;
  color: var(--app-accent);
}

.flow-icon {
  display: grid;
  place-items: center;
  width: 40px;
  height: 40px;
  border: 1px solid rgba(var(--app-accent-rgb), 0.35);
  border-radius: var(--app-radius-xs);
  background: rgba(var(--app-accent-rgb), 0.08);
  color: var(--app-accent);
}

.flow-title {
  font-size: 13px;
  font-weight: 600;
  color: var(--app-text);
}

.flow-desc {
  font-size: 12px;
  line-height: 1.5;
  color: var(--app-text-tertiary);
}

.flow-arrow {
  align-self: center;
  flex-shrink: 0;
  color: var(--app-text-tertiary);
}

.flow-note {
  margin: 24px auto 0;
  max-width: 720px;
  font-size: 13px;
  line-height: 1.8;
  text-align: center;
  color: var(--app-text-secondary);
}

/* 流程节点上的状态徽标（自动修复已关闭） */
.flow-badge {
  border: 1px solid rgba(var(--app-danger-rgb), 0.4);
  border-radius: var(--app-radius-xs);
  background: rgba(var(--app-danger-rgb), 0.08);
  padding: 1px 6px;
  font-size: 12px;
  line-height: 1.5;
  color: var(--app-danger);
}


.filter-bar {
  margin-bottom: 16px;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  padding: 12px;
}

.empty-hero {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 12px;
  padding: 72px 16px;
  margin-bottom: 16px;
}

.empty-hero-icon {
  color: var(--app-text-tertiary);
}

.empty-hero-text {
  margin: 0;
  font-size: 14px;
  color: var(--app-text-secondary);
}

.tpl-section {
  margin-top: 32px;
}

.tpl-head {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 12px;
}

.tpl-title {
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
}

.tpl-grid {
  display: grid;
  grid-template-columns: repeat(4, 1fr);
  gap: 12px;

  @media (max-width: 1100px) {
    grid-template-columns: repeat(2, 1fr);
  }
}

/* 系统内置任务：一行 4 个，宽窗口不足时按 3/2/1 列回落 */
.tpl-grid--builtin {
  grid-template-columns: repeat(4, minmax(0, 1fr));

  @media (max-width: 1240px) {
    grid-template-columns: repeat(3, minmax(0, 1fr));
  }

  @media (max-width: 1024px) {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  @media (max-width: 720px) {
    grid-template-columns: minmax(0, 1fr);
  }
}

.tpl-card {
  display: flex;
  align-items: center;
  gap: 12px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-white);
  padding: 12px 14px;
  text-align: left;
  cursor: pointer;
  transition: border-color 0.2s, box-shadow 0.2s;

  &:hover {
    border-color: rgba(var(--app-accent-rgb), 0.4);
    box-shadow: 0 2px 8px rgba(0, 0, 0, 0.06);
  }
}

.tpl-icon {
  display: grid;
  place-items: center;
  width: 34px;
  height: 34px;
  flex-shrink: 0;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  color: var(--app-text-soft);
}

.tpl-meta {
  display: flex;
  min-width: 0;
  flex-direction: column;
  gap: 3px;
}

.tpl-name {
  font-size: 13px;
  font-weight: 500;
  color: var(--app-text);
}

.tpl-desc {
  overflow: hidden;
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  font-size: 12px;
  line-height: 1.5;
  color: var(--app-text-tertiary);
}

.builtin-section {
  margin-top: 0;
  margin-bottom: 24px;
}

/* 内置任务卡片：纵向排布（标题 / 周期 / 描述 / 操作），内容占满卡片宽度 */
.tpl-card--builtin {
  flex-direction: column;
  align-items: stretch;
  gap: 0;
  height: 100%;
  padding: 12px 14px 8px;

  &:hover {
    border-color: rgba(var(--app-accent-rgb), 0.4);
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.08);
  }

  .tpl-icon {
    width: 28px;
    height: 28px;
    border-color: rgba(var(--app-accent-rgb), 0.22);
    border-radius: var(--app-radius-sm);
    background: rgba(var(--app-accent-rgb), 0.08);
    color: var(--app-accent);
    transition: border-color 0.2s, background-color 0.2s;
  }

  &:hover .tpl-icon {
    border-color: rgba(var(--app-accent-rgb), 0.4);
    background: rgba(var(--app-accent-rgb), 0.14);
  }

  .tpl-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    font-size: 13px;
    font-weight: 600;
    line-height: 1.4;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.builtin-head {
  display: flex;
  align-items: center;
  gap: 9px;
  min-width: 0;
}

.builtin-tag {
  flex-shrink: 0;
  border: 1px solid rgba(var(--app-accent-rgb), 0.28);
  border-radius: 4px;
  background: rgba(var(--app-accent-rgb), 0.1);
  padding: 0 5px;
  font-size: 11px;
  font-weight: 500;
  line-height: 17px;
  color: var(--app-accent);
}

.builtin-schedule {
  display: flex;
  align-items: flex-start;
  gap: 5px;
  margin: 10px 0 0;
  font-size: 12px;
  line-height: 1.55;
  color: var(--app-text-secondary);
}

.builtin-schedule-icon {
  flex-shrink: 0;
  margin-top: 2px;
  color: var(--app-text-tertiary);
}

.builtin-schedule-text {
  min-width: 0;
  overflow: hidden;
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
}

.builtin-desc {
  overflow: hidden;
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  margin: 3px 0 8px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-tertiary);
}

.builtin-actions {
  display: flex;
  align-items: center;
  gap: 2px;
  margin-top: auto;
  padding-top: 8px;
  border-top: 1px solid var(--app-line-dark);
}

.builtin-action {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  border: 0;
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 2px 6px;
  font-size: 12px;
  line-height: 1.5;
  color: var(--app-text-tertiary);
  cursor: pointer;
  transition: color 0.2s, background-color 0.2s;

  &:first-child {
    margin-left: -6px;
  }

  &:hover {
    background: rgba(var(--app-accent-rgb), 0.1);
    color: var(--app-accent);
  }
}

.interval-row {
  display: flex;
  align-items: center;
  gap: 8px;
}

.smart-analysis-toggle {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  padding: 12px;
}

.form-hint {
  color: var(--app-text-tertiary);
  font-size: 12px;
  line-height: 1.5;
}

.detail-stack {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.detail-row {
  display: flex;
  gap: 12px;
  align-items: flex-start;
}

.detail-label {
  flex-shrink: 0;
  width: 64px;
  padding-top: 2px;
  color: var(--app-text-secondary);
}

.detail-value {
  font-size: 13px;
  line-height: 1.6;
  color: var(--app-text);
}

.search-box {
  position: relative;
  min-width: 240px;
  flex: 1;
}

.search-icon {
  position: absolute;
  left: 12px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--app-text-tertiary);
  pointer-events: none;
}

.search-box .search-input {
  padding-left: 36px;
  font-size: 14px;
}

.table-card {
  overflow: hidden;
}

.task-table {
  width: 100%;
  font-size: 14px;
  border-collapse: collapse;

  th {
    border-bottom: 1px solid var(--app-line-dark);
    padding: 12px 16px;
    text-align: left;
    font-weight: 500;
    color: var(--app-text-secondary);
  }

  td {
    padding: 12px 16px;
    border-bottom: 1px solid var(--app-line);
    vertical-align: top;
  }

  tbody tr:last-child td {
    border-bottom: none;
  }
}

.th-right {
  text-align: right !important;
}

.td-right {
  text-align: right;
}

.task-row {
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.name-cell {
  display: flex;
  align-items: flex-start;
  gap: 8px;
}

.task-name {
  font-size: 14px;
  color: var(--app-text);
}

.task-type-tag {
  margin-left: 6px;
  border-radius: 3px;
  border: 1px solid rgba(var(--app-warning-rgb), 0.35);
  background: rgba(var(--app-warning-rgb), 0.08);
  padding: 0 4px;
  font-size: 12px;
  font-weight: 400;
  color: var(--app-warning);
  vertical-align: 1px;
}

.task-desc {
  margin-top: 2px;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.cron-cell {
  font-size: 12px;
  color: var(--app-accent);
  white-space: nowrap;
}

.content-cell {
  max-width: 380px;
}

.content-text {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--app-text-soft);
}

.cell-nowrap {
  white-space: nowrap;
}

.cell-soft {
  font-size: 12px;
  color: var(--app-text-soft);
}

.icon-btn {
  display: inline-grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  color: var(--app-text-secondary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }

  &--danger:hover {
    color: var(--app-danger);
  }
}

.empty-row {
  padding: 48px 16px;
  text-align: center;
  font-size: 14px;
  color: var(--app-text-secondary);
}

.table-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-top: 1px solid var(--app-line-dark);
  padding: 12px 16px;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.form-stack {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.form-label {
  margin-bottom: 6px;
  display: block;
  color: var(--app-text-secondary);
}

.form-input {
  font-size: 14px;
}

.form-textarea {
  width: 100%;
  min-height: 80px;
  padding: 8px 12px;
  resize: vertical;
}

.form-tip {
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-info-rgb), 0.3);
  background: rgba(var(--app-info-rgb), 0.06);
  padding: 8px 12px;
  font-size: 12px;
  color: var(--app-info);
}

.tip-icon {
  margin-right: 6px;
  vertical-align: -2px;
}

.form-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  border-top: 1px solid var(--app-line-dark);
  padding-top: 16px;
}

.alert-lifecycle-card {
  padding: 20px 24px 24px;
}

.alert-lifecycle-head {
  display: flex;
  align-items: center;
  gap: 6px;
}

.alert-block {
  margin-top: 16px;
  border-top: 1px solid var(--app-line);
  padding-top: 14px;
}

.alert-block-title {
  margin-bottom: 10px;
  font-size: 12px;
  font-weight: 600;
  color: var(--app-text);
}

.alert-src-grid {
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 8px;

  @media (max-width: 720px) {
    grid-template-columns: 1fr;
  }
}

.alert-src-item {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  padding: 8px 10px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-secondary);
}

.alert-src-no {
  flex-shrink: 0;
  margin-top: 1px;
  font-size: 12px;
  color: var(--app-accent);
}

.consume-steps {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.consume-step {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-secondary);
}

.consume-step-no {
  display: grid;
  flex-shrink: 0;
  place-items: center;
  width: 18px;
  height: 18px;
  margin-top: 1px;
  border: 1px solid rgba(var(--app-accent-rgb), 0.3);
  border-radius: 50%;
  background: rgba(var(--app-accent-rgb), 0.08);
  font-size: 12px;
  color: var(--app-accent);
}

/* 风险分级体系：危险等级定义卡片 */
.risk-card {
  padding: 20px 24px 24px;
}

.risk-block {
  margin-top: 16px;
  border-top: 1px solid var(--app-line);
  padding-top: 14px;
}

.risk-block-title {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 10px;
  font-size: 12px;
  font-weight: 600;
  color: var(--app-text);
}

.risk-level-grid {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 8px;

  @media (max-width: 900px) {
    grid-template-columns: repeat(2, 1fr);
  }

  @media (max-width: 560px) {
    grid-template-columns: 1fr;
  }
}

.risk-level-grid--five {
  grid-template-columns: repeat(5, 1fr);

  @media (max-width: 1100px) {
    grid-template-columns: repeat(3, 1fr);
  }

  @media (max-width: 720px) {
    grid-template-columns: repeat(2, 1fr);
  }

  @media (max-width: 440px) {
    grid-template-columns: 1fr;
  }
}

.risk-level-item {
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-bg-muted);
  padding: 10px 12px;
}

.risk-level-head {
  display: flex;
  align-items: center;
  gap: 8px;
}

.risk-level-tag {
  padding: 2px 6px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-white);
  font-size: 12px;
  text-transform: uppercase;
  letter-spacing: 0.03em;
  color: var(--app-text-secondary);
}

.risk-level-name {
  font-size: 12px;
  font-weight: 600;
  color: var(--app-text);
}

.risk-level-def {
  margin: 8px 0 0;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-secondary);
}

.risk-level-control {
  margin: 6px 0 0;
  font-size: 12px;
  line-height: 1.5;
  color: var(--app-accent);
}

.risk-level-item--ok .risk-level-tag {
  color: var(--app-success);
  border-color: rgba(var(--app-success-rgb), 0.4);
}

.risk-level-item--warn .risk-level-tag {
  color: var(--app-warning);
  border-color: rgba(var(--app-warning-rgb), 0.4);
}

.risk-level-item--danger .risk-level-tag {
  color: var(--app-danger);
  border-color: rgba(var(--app-danger-rgb), 0.4);
}

.risk-level-item--accent .risk-level-tag {
  color: var(--app-accent);
  border-color: rgba(var(--app-accent-rgb), 0.4);
}
</style>
