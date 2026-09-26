import { defineStore } from 'pinia'
import { ref, computed, watch } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import apiList from '@/api/apiList'
import { isMock } from '@/mock'
import type opsScanApi from '@/api/moudels/opsScan'
import type { ScanRuleVo, ScanTaskVo, ScanTaskSavePayload, FindingVo, ScanPlatform } from '@/api/moudels/opsScan'
import { parseMetricTime } from './servers'

const $api = apiList as { opsScan: typeof opsScanApi }

export type ScanCategory = 'fault' | 'anomaly' | 'security' | 'virus'
export type FindingStatus = 'open' | 'resolved' | 'ignored'
export type { ScanPlatform }
/** 平台筛选值：'linux' | 'windows'（不含 any，通用规则对所有系统生效） */
export type ScanPlatformFilter = Exclude<ScanPlatform, 'any'>

/** 规则适用系统（后端 platform 字段上线前按 linux 兼容） */
export function rulePlatformOf(rule: ScanRuleVo): ScanPlatform {
    return rule.platform ?? 'linux'
}

/** 规则是否适用于目标系统：专用规则需系统一致，通用规则恒适用 */
export function ruleAppliesToPlatform(rule: ScanRuleVo, platform: ScanPlatformFilter): boolean {
    const p = rulePlatformOf(rule)
    return p === 'any' || p === platform
}

export interface ScanTask extends Omit<ScanTaskVo, 'lastRunAt'> {
    /** 上次运行时间（ms 时间戳，由 UTC 字符串解析） */
    lastRunAt?: number
}

export interface Finding extends Omit<FindingVo, 'firstSeen' | 'lastSeen' | 'resolvedAt'> {
    firstSeen?: number
    lastSeen?: number
    resolvedAt?: number
}

// 自动扫描：规则目录 / 扫描任务 / 隐患列表（隐患走服务端过滤 + 分页）
export const useOpsScanStore = defineStore('opsScan', () => {
    // ─── 规则 ───
    const rules = ref<ScanRuleVo[]>([])
    const rulesLoading = ref(false)
    const ruleCategory = ref<ScanCategory | null>(null)
    /** 规则数据源筛选：null=全部，true=数据库规则，false=服务器规则 */
    const ruleDatabase = ref<boolean | null>(null)
    /** 规则关键词（匹配规则名称 / 描述） */
    const ruleKeyword = ref('')
    /** 规则适用系统筛选：null=全部，'linux' | 'windows'=选中系统（含通用规则） */
    const rulePlatform = ref<ScanPlatformFilter | null>(null)

    /** 当前系统筛选命中的规则（未筛选时为全部规则），用于规则计数 */
    const rulesForPlatform = computed(() => {
        const platform = rulePlatform.value
        return platform ? rules.value.filter((r) => ruleAppliesToPlatform(r, platform)) : rules.value
    })

    const filteredRules = computed(() => {
        const kw = ruleKeyword.value.trim().toLowerCase()
        return rules.value.filter((r) => {
            if (ruleCategory.value && r.category !== ruleCategory.value) return false
            if (ruleDatabase.value !== null && r.database !== ruleDatabase.value) return false
            if (rulePlatform.value && !ruleAppliesToPlatform(r, rulePlatform.value)) return false
            if (kw && !r.title.toLowerCase().includes(kw) && !r.description.toLowerCase().includes(kw))
                return false
            return true
        })
    })

    async function loadRules() {
        rulesLoading.value = true
        try {
            rules.value = await $api.opsScan.scanRuleList()
        } finally {
            rulesLoading.value = false
        }
    }

    async function setRuleEnabled(ruleId: string, enabled: boolean) {
        await $api.opsScan.scanRuleSetEnabled(ruleId, enabled)
        const rule = rules.value.find((r) => r.id === ruleId)
        if (rule) rule.enabled = enabled
    }

    // ─── 任务 ───
    const tasks = ref<ScanTask[]>([])
    const tasksLoading = ref(false)
    /** 正在执行「立即扫描」的任务 id 集合（scanTaskRun 同步等待扫描完成） */
    const runningIds = ref<string[]>([])
    /** 「立即扫描」执行进度：taskId → 已执行规则数 / 规则总数（由 ops_scan_progress 事件驱动） */
    const runProgress = ref<Record<string, { executed: number; total: number }>>({})

    async function loadTasks() {
        tasksLoading.value = true
        try {
            const list = await $api.opsScan.scanTaskList()
            tasks.value = list.map((t) => ({
                ...t,
                lastRunAt: t.lastRunAt ? parseMetricTime(t.lastRunAt) : undefined,
            }))
        } finally {
            tasksLoading.value = false
        }
    }

    async function saveTask(req: ScanTaskSavePayload) {
        await $api.opsScan.scanTaskSave(req)
        await loadTasks()
    }

    async function toggleTask(task: ScanTask, enabled: boolean) {
        await $api.opsScan.scanTaskSave({
            id: task.id,
            name: task.name,
            serverScope: task.serverScope,
            ruleIds: task.ruleIds,
            intervalSecs: task.intervalSecs,
            enabled,
        })
        task.enabled = enabled
    }

    async function removeTask(id: string) {
        await $api.opsScan.scanTaskDelete(id)
        tasks.value = tasks.value.filter((t) => t.id !== id)
    }

    async function runTask(id: string) {
        if (runningIds.value.includes(id)) return
        runningIds.value = [...runningIds.value, id]
        let unlisten: UnlistenFn | undefined
        try {
            // 扫描期间监听后端进度事件（规则总数 = 规则数 × 目标服务器数）；mock 模式无事件
            if (!isMock) {
                unlisten = await listen<{
                    taskId: string
                    executedRules: number
                    totalRules: number
                }>('ops_scan_progress', (e) => {
                    if (e.payload.taskId !== id) return
                    runProgress.value = {
                        ...runProgress.value,
                        [id]: { executed: e.payload.executedRules, total: e.payload.totalRules },
                    }
                })
            }
            await $api.opsScan.scanTaskRun(id)
            await loadTasks()
            await loadFindings()
        } finally {
            unlisten?.()
            const next = { ...runProgress.value }
            delete next[id]
            runProgress.value = next
            runningIds.value = runningIds.value.filter((x) => x !== id)
        }
    }

    // ─── 隐患 ───
    const findings = ref<Finding[]>([])
    const findingsTotal = ref(0)
    const findingsLoading = ref(false)
    const findingStatus = ref<FindingStatus | null>(null)
    const findingCategory = ref<ScanCategory | null>(null)
    const findingServerId = ref('')
    /** 隐患关键词（匹配名称 / 描述，走服务端过滤） */
    const findingKeyword = ref('')
    /** 隐患类型筛选：null=全部，true=数据库规则隐患，false=服务器规则隐患 */
    const findingDatabase = ref<boolean | null>(null)
    const findingPage = ref(1)
    const findingPageSize = ref(10)

    async function loadFindings() {
        findingsLoading.value = true
        try {
            const page = await $api.opsScan.findingList({
                serverId: (findingServerId.value || '').trim() || undefined,
                status: findingStatus.value || undefined,
                category: findingCategory.value || undefined,
                keyword: (findingKeyword.value || '').trim() || undefined,
                database: findingDatabase.value ?? undefined,
                page: findingPage.value,
                pageSize: findingPageSize.value,
            })
            findings.value = page.list.map((f) => ({
                ...f,
                firstSeen: f.firstSeen ? parseMetricTime(f.firstSeen) : undefined,
                lastSeen: f.lastSeen ? parseMetricTime(f.lastSeen) : undefined,
                resolvedAt: f.resolvedAt ? parseMetricTime(f.resolvedAt) : undefined,
            }))
            findingsTotal.value = page.total
        } finally {
            findingsLoading.value = false
        }
    }

    async function setFindingStatus(id: string, status: FindingStatus) {
        await $api.opsScan.findingUpdateStatus(id, status)
        await loadFindings()
    }

    /** 批量流转：将当前过滤范围（服务器 + 类别 + 类型 + 关键词）内所有 open 记录更新为目标状态，返回更新条数 */
    async function batchSetFindingStatus(status: FindingStatus) {
        const updated = await $api.opsScan.findingBatchUpdateStatus({
            serverId: (findingServerId.value || '').trim() || undefined,
            category: findingCategory.value || undefined,
            keyword: (findingKeyword.value || '').trim() || undefined,
            database: findingDatabase.value ?? undefined,
            status,
        })
        await loadFindings()
        return updated
    }

    // 过滤条件变更时回到第一页并重新查询
    watch([findingStatus, findingCategory, findingServerId, findingKeyword, findingDatabase], () => {
        findingPage.value = 1
        loadFindings().catch(() => {})
    })
    watch([findingPage, findingPageSize], () => {
        loadFindings().catch(() => {})
    })

    async function init() {
        await Promise.all([loadRules(), loadTasks(), loadFindings()])
    }

    return {
        rules,
        rulesLoading,
        ruleCategory,
        ruleDatabase,
        ruleKeyword,
        rulePlatform,
        rulesForPlatform,
        filteredRules,
        loadRules,
        setRuleEnabled,
        tasks,
        tasksLoading,
        runningIds,
        runProgress,
        loadTasks,
        saveTask,
        toggleTask,
        removeTask,
        runTask,
        findings,
        findingsTotal,
        findingsLoading,
        findingStatus,
        findingCategory,
        findingServerId,
        findingKeyword,
        findingDatabase,
        findingPage,
        findingPageSize,
        loadFindings,
        setFindingStatus,
        batchSetFindingStatus,
        init,
    }
})
