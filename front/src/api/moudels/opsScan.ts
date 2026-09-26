import { invokeCommand } from '@/utils/invoke'

/** 规则适用操作系统：linux / windows 为对应系统专用，any 为通用 */
export type ScanPlatform = 'linux' | 'windows' | 'any'

/** 扫描规则（与后端 ScanRuleVo serde camelCase 一致） */
export interface ScanRuleVo {
    id: string
    /** fault / anomaly / security / virus */
    category: 'fault' | 'anomaly' | 'security' | 'virus'
    /** info / warning / critical */
    level: 'info' | 'warning' | 'critical'
    title: string
    description: string
    /** 重规则（扫描开销大，默认禁用） */
    heavy: boolean
    /** 有效启停状态 */
    enabled: boolean
    /** 是否数据库规则（经数据源连接执行） */
    database: boolean
    /** 适用操作系统（引擎按目标服务器系统选用规则集） */
    platform: ScanPlatform
}

/** 自动扫描任务（与后端 ScanTaskVo serde camelCase 一致） */
export interface ScanTaskVo {
    id: string
    name: string
    /** 目标服务器范围（如 'all' 或逗号分隔的服务器 ID） */
    serverScope: string
    ruleIds: string[]
    /** 扫描间隔（秒） */
    intervalSecs: number
    /** 每日定点执行时刻（HH:MM，本地时区；null/缺省 = 按 intervalSecs 周期执行） */
    dailyTime?: string | null
    enabled: boolean
    lastRunAt?: string
    lastStatus?: string
    createTime?: string
    updateTime?: string
}

/** 保存扫描任务请求（无 id 为新建） */
export interface ScanTaskSavePayload {
    id?: string
    name: string
    serverScope: string
    ruleIds: string[]
    intervalSecs: number
    /** 每日定点执行时刻（HH:MM；不传 = 更新时保留原值，传空串 = 清除） */
    dailyTime?: string | null
    enabled: boolean
}

/** 扫描发现（与后端 FindingVo serde camelCase 一致） */
export interface FindingVo {
    id: string
    serverId: string
    taskId: string
    ruleId: string
    /** fault / anomaly / security */
    category: string
    /** info / warning / critical */
    level: string
    title: string
    detail?: string
    evidence?: string
    /** open / resolved / ignored */
    status: 'open' | 'resolved' | 'ignored'
    firstSeen?: string
    lastSeen?: string
    resolvedAt?: string
}

/** 扫描发现查询条件 */
export interface FindingQueryFilter {
    serverId?: string
    status?: string
    category?: string
    /** 关键词（匹配隐患名称 / 描述） */
    keyword?: string
    /** 类型筛选：true=数据库规则隐患，false=服务器规则隐患，不传=全部 */
    database?: boolean
    page?: number
    pageSize?: number
}

/** 扫描发现分页结果 */
export interface FindingPage {
    total: number
    list: FindingVo[]
}

const opsScan = {
    /** 扫描规则列表（内置规则目录） */
    scanRuleList() {
        return invokeCommand<ScanRuleVo[]>('ops_scan_rule_list')
    },
    /** 启停单条扫描规则 */
    scanRuleSetEnabled(ruleId: string, enabled: boolean) {
        return invokeCommand<null>('ops_scan_rule_set_enabled', { ruleId, enabled })
    },
    /** 自动扫描任务列表 */
    scanTaskList() {
        return invokeCommand<ScanTaskVo[]>('ops_scan_task_list')
    },
    /** 保存扫描任务（无 id 为新建） */
    scanTaskSave(req: ScanTaskSavePayload) {
        return invokeCommand<ScanTaskVo>('ops_scan_task_save', { input: req })
    },
    /** 删除扫描任务 */
    scanTaskDelete(id: string) {
        return invokeCommand<boolean>('ops_scan_task_delete', { id })
    },
    /** 立即触发一次扫描 */
    scanTaskRun(id: string) {
        return invokeCommand<null>('ops_scan_task_run', { id })
    },
    /** 扫描发现分页查询 */
    findingList(req: FindingQueryFilter) {
        return invokeCommand<FindingPage>('ops_finding_list', { ...req })
    },
    /** 更新发现状态（open / resolved / ignored） */
    findingUpdateStatus(id: string, status: string) {
        return invokeCommand<null>('ops_finding_update_status', { id, status })
    },
    /** 批量更新发现状态：将过滤范围内所有 open 记录流转为目标状态，返回更新条数 */
    findingBatchUpdateStatus(req: { serverId?: string; category?: string; keyword?: string; database?: boolean; status: string }) {
        return invokeCommand<number>('ops_finding_batch_update_status', { ...req })
    },
}

export default opsScan
