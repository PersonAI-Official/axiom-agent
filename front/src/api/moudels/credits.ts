import { invokeCommand } from '@/utils/invoke'

/** 会员信息（未开通会员时为 null） */
export type CreditsMembership = {
    level: string | null
    levelName: string | null
    /** 本周期总积分额度（剩余 + 周期内已用） */
    tokenQuota: number
    startedAt: string | null
    expiredAt: string | null
    isActive: boolean
}

/** 时间段汇总统计 */
export type CreditsPeriodSummary = {
    totalRequests: number
    totalTokens: number
    totalPoints: number
    estimatedCost: number
}

/** 积分使用情况（配额概览，服务端按会员周期自动计算时间范围） */
export type CreditsQuota = {
    membership: CreditsMembership | null
    today: CreditsPeriodSummary
    period: CreditsPeriodSummary
    usedTokens: number
    usedPoints: number
    remainingTokens: number
    /** 使用率百分比（0~100） */
    usagePercent: number
    /** 周期剩余天数 */
    remainingDays: number
}

/** 消耗记录条目（调用历史） */
export type CreditsHistoryItem = {
    id: string | null
    modelId: string | null
    modelName: string | null
    /** 请求类型（chat/embedding/stt 等） */
    requestType: string | null
    productCode: string | null
    productVersion: string | null
    promptTokens: number | null
    completionTokens: number | null
    cachedTokens: number | null
    totalTokens: number | null
    /** 本次调用实际扣减的积分数 */
    points: number
    estimatedCost: number
    /** 耗时（毫秒） */
    latencyMs: number | null
    createdAt: string | null
}

/** 消耗记录分页 */
export type CreditsHistoryPage = {
    items: CreditsHistoryItem[]
    total: number
}

/** 签到奖励规则档位（连续天数 >= minContinuousDays 时命中本档位） */
export type CheckinRule = {
    minContinuousDays: number
    rewardPoints: number
}

/** 签到记录 */
export type CheckinRecord = {
    id: string | null
    /** 签到日期（东八区自然日 yyyy-MM-dd） */
    checkinDate: string | null
    continuousDays: number | null
    points: number
    createdAt: string | null
}

/** 签到状态（聚合概览、奖励规则与最近记录，一次拉取） */
export type CheckinStatus = {
    todayCheckedIn: boolean
    continuousDays: number
    totalPoints: number
    totalDays: number
    /** 今天签到可获得的奖励积分（已签到时为今天实际获得的积分） */
    todayRewardPoints: number
    /** 下一更高档位的起始连续天数（已是最高档时为 null） */
    nextRuleMinDays: number | null
    nextRulePoints: number | null
    rules: CheckinRule[]
    /** 最近签到记录（按签到时间倒序，最多 30 条） */
    recentRecords: CheckinRecord[]
}

const credits = {
    /** 积分使用情况（配额概览） */
    getQuota() {
        return invokeCommand<CreditsQuota>('get_credits_quota')
    },
    /** 消耗记录分页（调用历史，按时间倒序） */
    getHistory(page = 1, pageSize = 20) {
        return invokeCommand<CreditsHistoryPage>('get_credits_history', { page, pageSize })
    },
    /** 签到状态 */
    getCheckinStatus() {
        return invokeCommand<CheckinStatus>('get_checkin_status')
    },
    /** 每日签到（每人每个自然日仅一次，重复签到由服务端拒绝） */
    checkin() {
        return invokeCommand<CheckinRecord>('daily_checkin')
    },
}

export default credits
