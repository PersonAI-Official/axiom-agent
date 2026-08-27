import { invokeCommand } from '@/utils/invoke'

export interface ScheduleTask {
    id: string
    agentId: string
    name: string
    description?: string
    cronExpression: string
    taskContent?: string
    workspaceId?: string
    questId?: string
    /** 巡检目标类型：server/database */
    targetType?: string
    /** 巡检目标ID列表（逗号分隔，空=该类型全部目标） */
    targetIds?: string
    /** 任务类型：dialog-对话任务 / script-脚本任务 */
    taskType?: string
    /** 脚本内容（仅脚本任务） */
    scriptContent?: string
    /** 脚本输出匹配值（仅脚本任务） */
    matchValue?: string
    createTime?: string
    updateTime?: string
}

export interface ScheduleTaskPage {
    records: ScheduleTask[]
    total: number
    page: number
    size: number
}

const schedule = {
    list(agentId?: string) {
        return invokeCommand<ScheduleTask[]>('list_schedule_tasks', { agentId })
    },
    page(params: { agentId?: string; keyword?: string; page?: number; size?: number } = {}) {
        return invokeCommand<ScheduleTaskPage>('page_schedule_tasks', params)
    },
    getById(id: string) {
        return invokeCommand<ScheduleTask>('get_schedule_task_by_id', { id })
    },
    create(payload: {
        agentId?: string
        name: string
        description?: string
        cronExpression: string
        taskContent?: string
        workspaceId?: string
        questId?: string
        targetType?: string
        targetIds?: string
        taskType?: string
        scriptContent?: string
        matchValue?: string
    }) {
        return invokeCommand<string>('create_schedule_task', { req: payload })
    },
    update(payload: {
        id: string
        name: string
        description?: string
        cronExpression: string
        taskContent?: string
        workspaceId?: string
        questId?: string
        targetType?: string
        targetIds?: string
        taskType?: string
        scriptContent?: string
        matchValue?: string
    }) {
        return invokeCommand<boolean>('update_schedule_task', { req: payload })
    },
    remove(id: string) {
        return invokeCommand<boolean>('delete_schedule_task', { id })
    },
}

export default schedule
