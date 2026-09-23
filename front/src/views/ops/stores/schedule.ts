import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type scheduleApi from '@/api/moudels/schedule'
import type { ScheduleTask } from '../types'
import { parseMetricTime, parseLocalTime } from './servers'

const $api = apiList as { ops: typeof opsApi; schedule: typeof scheduleApi }

export interface AddScheduleTaskInput {
  name: string
  description: string
  cronExpression: string
  taskContent: string
  /** 任务类型：dialog-对话任务 / script-脚本任务 */
  taskType: 'dialog' | 'script'
  /** 脚本内容（仅脚本任务） */
  scriptContent: string
  /** 脚本输出匹配值（仅脚本任务） */
  matchValue: string
  targetType: 'server' | 'database'
  /** 目标ID数组（空=该类型全部目标） */
  targetIds: string[]
}

// 定时任务：对接真实 schedule 命令，按运维助手 agentId 过滤（巡检任务由定时任务引擎驱动，§4.7）
export const useOpsScheduleStore = defineStore('opsSchedule', () => {
    const tasks = ref<ScheduleTask[]>([])
    const keyword = ref('')
    const loading = ref(false)
    let agentId = ''
    let initPromise: Promise<void> | null = null

    const filtered = computed(() => {
        const kw = keyword.value.trim().toLowerCase()
        return tasks.value.filter(
            (t) =>
                !kw ||
        t.name.toLowerCase().includes(kw) ||
        t.taskContent.toLowerCase().includes(kw) ||
        t.cronExpression.includes(kw)
        )
    })

    async function refresh() {
        loading.value = true
        try {
            const list = await $api.schedule.list(agentId)
            tasks.value = list.map((t) => ({
                id: t.id,
                name: t.name,
                description: t.description ?? '',
                cronExpression: t.cronExpression,
                taskContent: t.taskContent ?? '',
                targetType: t.targetType === 'database' ? 'database' : 'server',
                targetIds: (t.targetIds ?? '').split(',').filter(Boolean),
                taskType: t.taskType === 'script' ? 'script' : 'dialog',
                scriptContent: t.scriptContent ?? '',
                matchValue: t.matchValue ?? '',
                // 后端暂无执行时间字段，页面展示「未执行」
                lastRunAt: undefined,
                // schedule_task.create_time 由后端以本地时间写入（chrono::Local::now），按本地时区解析
                createdAt: parseLocalTime(t.createTime),
            }))
        } finally {
            loading.value = false
        }
    }

    async function init(): Promise<void> {
        if (initPromise) return initPromise
        initPromise = (async () => {
            const agent = await $api.ops.agentEnsure()
            agentId = agent.id
            await refresh()
        })()
        return initPromise
    }

    async function add(input: AddScheduleTaskInput): Promise<void> {
        await $api.schedule.create({
            agentId,
            name: input.name,
            description: input.description,
            cronExpression: input.cronExpression,
            taskContent: input.taskContent,
            taskType: input.taskType,
            scriptContent: input.scriptContent,
            matchValue: input.matchValue,
            targetType: input.targetType,
            targetIds: input.targetIds.join(','),
        })
        await refresh()
    }

    async function remove(id: string) {
        await $api.schedule.remove(id)
        tasks.value = tasks.value.filter((t) => t.id !== id)
    }

    return { tasks, keyword, loading, filtered, init, refresh, add, remove }
})
