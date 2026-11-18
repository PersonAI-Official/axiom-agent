<script setup lang="ts">
defineOptions({ name: 'OpsCreditsPage' })
import { computed, onMounted, ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { usePersonAiStore } from '../stores/personAi'
import { usePersonAiLogin } from '../composables/usePersonAiLogin'
import { Coin } from '@element-plus/icons-vue'
import apiList from '@/api/apiList'
import { openExternalUrl } from '@/utils/tauri'
import type { CreditsHistoryItem, CreditsQuota, CheckinStatus } from '@/api/moudels/credits'

const $api = apiList as any
const personAi = usePersonAiStore()
const {
    starting: personAiLoginStarting,
    waiting: personAiLoginWaiting,
    startLogin: startPersonAiLogin,
    reopenLoginPage: reopenPersonAiLogin,
} = usePersonAiLogin()

// 充值获取积分：沿用原有「获取积分」入口的 Web 门户积分页
const CREDITS_URL = 'https://personai.chat/person-ai-index/user/home/credits'

const openRechargePage = () => {
    void openExternalUrl(CREDITS_URL)
}

// ==================== 数据加载 ====================

const quota = ref<CreditsQuota | null>(null)
const quotaLoading = ref(false)

const checkin = ref<CheckinStatus | null>(null)
const checkinLoading = ref(false)
const checkinSubmitting = ref(false)

const history = ref<CreditsHistoryItem[]>([])
const historyTotal = ref(0)
const historyPage = ref(1)
const historyPageSize = 10
const historyLoading = ref(false)

const loadQuota = async () => {
    quotaLoading.value = true
    try {
        quota.value = await $api.credits.getQuota()
    } catch (error) {
        console.error('[Credits] 配额概览加载失败:', error)
    } finally {
        quotaLoading.value = false
    }
}

const loadCheckin = async () => {
    checkinLoading.value = true
    try {
        checkin.value = await $api.credits.getCheckinStatus()
    } catch (error) {
        console.error('[Credits] 签到状态加载失败:', error)
    } finally {
        checkinLoading.value = false
    }
}

const loadHistory = async (page = 1) => {
    historyLoading.value = true
    try {
        const result = await $api.credits.getHistory(page, historyPageSize)
        history.value = result?.items ?? []
        historyTotal.value = result?.total ?? 0
        historyPage.value = page
    } catch (error) {
        console.error('[Credits] 消耗记录加载失败:', error)
    } finally {
        historyLoading.value = false
    }
}

const handleHistoryPageChange = (page: number) => {
    void loadHistory(page)
}

/** 每日签到：成功后刷新配额与签到状态（积分到账） */
const handleCheckin = async () => {
    if (checkinSubmitting.value) return
    checkinSubmitting.value = true
    try {
        const record = await $api.credits.checkin()
        ElMessage.success(`签到成功，获得 ${fmtPoints(record?.points)} 积分`)
        void loadCheckin()
        void loadQuota()
    } catch (error) {
        console.error('[Credits] 签到失败:', error)
    } finally {
        checkinSubmitting.value = false
    }
}

// ==================== 签到日历 ====================

const CALENDAR_WEEKDAYS = ['一', '二', '三', '四', '五', '六', '日']

/** 签到日期 → 当日积分（recentRecords 最多 30 条，足以覆盖当月） */
const checkedDatePoints = computed(() => {
    const map = new Map<string, number>()
    for (const r of checkin.value?.recentRecords ?? []) {
        if (r.checkinDate && !map.has(r.checkinDate)) map.set(r.checkinDate, r.points)
    }
    return map
})

/** 当月日历格子（周一开头，前置补位）：标记已签 / 今天 / 未来 */
const calendarCells = computed(() => {
    const now = new Date()
    const y = now.getFullYear()
    const m = now.getMonth()
    const pad = (n: number) => String(n).padStart(2, '0')
    const todayKey = `${y}-${pad(m + 1)}-${pad(now.getDate())}`
    const lead = (new Date(y, m, 1).getDay() + 6) % 7
    type Cell = { key: string; day: number; checked: boolean; points: number | null; today: boolean; future: boolean }
    const cells: Cell[] = []
    for (let i = 0; i < lead; i++) {
        cells.push({ key: `blank-${i}`, day: 0, checked: false, points: null, today: false, future: false })
    }
    for (let d = 1; d <= new Date(y, m + 1, 0).getDate(); d++) {
        const key = `${y}-${pad(m + 1)}-${pad(d)}`
        const points = checkedDatePoints.value.get(key) ?? null
        cells.push({ key, day: d, checked: points != null, points, today: key === todayKey, future: key > todayKey })
    }
    return cells
})

const calendarMonthLabel = computed(() => {
    const now = new Date()
    return `${now.getFullYear()}年${now.getMonth() + 1}月`
})

const loadAll = () => {
    void loadQuota()
    void loadCheckin()
    void loadHistory()
}

onMounted(async () => {
    await personAi.ensureLoaded()
    if (!personAi.loggedIn) return
    loadAll()
})

// 登录在后台轮询完成（用户可能停在积分页等待浏览器授权），登录成功后补齐数据
watch(
    () => personAi.loggedIn,
    (loggedIn) => {
        if (loggedIn) loadAll()
    },
)

// ==================== 展示格式化 ====================

/** 积分：整数不加小数，小数最多保留 2 位 */
const fmtPoints = (v?: number | null) => {
    if (v == null || Number.isNaN(v)) return '0'
    return v.toLocaleString('zh-CN', { maximumFractionDigits: 2 })
}

/** 大数缩写：按 万/亿 换算（剩余积分、总额度） */
const fmtCompact = (v?: number | null) => {
    if (v == null || Number.isNaN(v)) return '0'
    if (v >= 1e8) return `${(v / 1e8).toFixed(2)}亿`
    if (v >= 1e4) return `${(v / 1e4).toFixed(2)}万`
    return fmtPoints(v)
}

const fmtInt = (v?: number | null) => (v == null || Number.isNaN(v) ? '0' : v.toLocaleString('zh-CN'))

const fmtTime = (t?: string | null) => (t ? t.replace('T', ' ').slice(0, 19) : '—')

const fmtLatency = (v?: number | null) => {
    if (v == null) return '—'
    return v < 1000 ? `${v}ms` : `${(v / 1000).toFixed(1)}s`
}

const REQUEST_TYPE_LABELS: Record<string, string> = {
    chat: '对话',
    embedding: '向量化',
    stt: '语音转写',
    tts: '语音合成',
    aigc: 'AIGC检测',
    search: '检索',
}

const typeLabel = (t?: string | null) => (t ? REQUEST_TYPE_LABELS[t.toLowerCase()] ?? t : '—')

const fmtDate = (t?: string | null) => (t ? t.slice(0, 10) : '—')

/** 本周期总额度：会员信息缺失时按 剩余 + 周期内已用 兜底（与服务端口径一致） */
const periodQuota = () => quota.value?.membership?.tokenQuota ?? ((quota.value?.usedPoints ?? 0) + (quota.value?.remainingTokens ?? 0))
</script>

<template>
    <div class="credits-page">
    <el-alert
        v-if="!personAi.loggedIn"
        class="credits-login-alert"
        type="warning"
        :closable="false"
        show-icon
        title="需要连接 Person-AI"
        description="积分、签到与消耗记录依赖 Person-AI 账号；登录后即可查看。"
    >
        <template #default>
            <el-button
                size="small"
                type="primary"
                :loading="personAiLoginStarting || personAiLoginWaiting"
                @click="startPersonAiLogin"
            >
                {{ personAiLoginWaiting ? '等待浏览器授权' : '登录 Person-AI' }}
            </el-button>
            <el-button v-if="personAiLoginWaiting" size="small" @click="reopenPersonAiLogin">
                重新打开浏览器
            </el-button>
        </template>
    </el-alert>
        <div class="page-content" v-loading="quotaLoading && checkinLoading">
            <!-- 头部：功能名 + 说明 + 充值获取积分入口（沿用原「获取积分」跳转地址） -->
            <div class="credits-header">
                <div class="credits-header-text">
                    <div class="credits-title">我的积分</div>
                    <div class="credits-headline">积分使用情况、每日签到与消耗记录总览；积分随模型调用实时扣减，签到与充值可补充额度。</div>
                </div>
                <el-button type="primary" :icon="Coin" @click="openRechargePage">
                    充值获取积分
                </el-button>
            </div>

            <!-- 积分使用情况 -->
            <div class="section-block">
                <div class="section-title">积分使用情况</div>
                <div class="stat-grid">
                    <div class="stat-card stat-card-primary">
                        <div class="stat-label">剩余积分</div>
                        <div class="stat-value">{{ fmtCompact(quota?.remainingTokens) }}</div>
                        <div class="stat-sub">
                            <template v-if="quota?.membership">
                                {{ quota.membership.levelName || '会员' }}
                                <template v-if="quota.membership.expiredAt">
                                    · {{ fmtDate(quota.membership.expiredAt) }} 到期
                                </template>
                                · 剩余 {{ quota.remainingDays }} 天
                            </template>
                            <template v-else>当前无生效会员周期</template>
                        </div>
                    </div>
                    <div class="stat-card">
                        <div class="stat-label">本周期使用率</div>
                        <div class="stat-value">{{ quota?.usagePercent ?? 0 }}%</div>
                        <el-progress
                            class="stat-progress"
                            :percentage="Math.min(100, Math.max(0, quota?.usagePercent ?? 0))"
                            :stroke-width="8"
                            :show-text="false"
                        />
                        <div class="stat-sub">
                            已用 {{ fmtPoints(quota?.usedPoints) }} / 额度 {{ fmtCompact(periodQuota()) }}
                        </div>
                    </div>
                    <div class="stat-card">
                        <div class="stat-label">今日消耗</div>
                        <div class="stat-value">{{ fmtPoints(quota?.today?.totalPoints) }}</div>
                        <div class="stat-sub">
                            调用 {{ fmtInt(quota?.today?.totalRequests) }} 次 · {{ fmtInt(quota?.today?.totalTokens) }} Tokens
                        </div>
                    </div>
                    <div class="stat-card">
                        <div class="stat-label">本周期消耗</div>
                        <div class="stat-value">{{ fmtPoints(quota?.period?.totalPoints) }}</div>
                        <div class="stat-sub">
                            调用 {{ fmtInt(quota?.period?.totalRequests) }} 次 · {{ fmtInt(quota?.usedTokens) }} Tokens
                        </div>
                    </div>
                </div>
            </div>

            <!-- 每日签到 -->
            <div class="section-block">
                <div class="section-title">每日签到</div>
                <div class="checkin-card" v-loading="checkinLoading">
                    <div class="checkin-rules">
                        <div class="checkin-side-title">奖励规则</div>
                        <div class="checkin-rule-tags">
                            <el-tag
                                v-for="rule in checkin?.rules ?? []"
                                :key="rule.minContinuousDays"
                                size="small"
                                class="checkin-rule-tag"
                            >
                                连续 ≥ {{ rule.minContinuousDays }} 天 +{{ fmtPoints(rule.rewardPoints) }}
                            </el-tag>
                        </div>
                    </div>
                    <div class="checkin-main">
                        <div class="checkin-streak">
                            <span class="checkin-streak-value">{{ checkin?.continuousDays ?? 0 }}</span>
                            <span class="checkin-streak-unit">连续签到（天）</span>
                        </div>
                        <div class="checkin-today">
                            今日可获 <span class="checkin-reward">+{{ fmtPoints(checkin?.todayRewardPoints) }}</span> 积分
                        </div>
                        <el-button
                            type="primary"
                            :disabled="checkin?.todayCheckedIn"
                            :loading="checkinSubmitting"
                            @click="handleCheckin"
                        >
                            {{ checkin?.todayCheckedIn ? '今日已签到' : '立即签到' }}
                        </el-button>
                        <div class="checkin-next-hint" v-if="checkin?.nextRuleMinDays != null">
                            再连续签到 {{ Math.max(0, (checkin.nextRuleMinDays ?? 0) - (checkin?.continuousDays ?? 0)) }} 天，
                            每次可获 +{{ fmtPoints(checkin?.nextRulePoints) }} 积分
                        </div>
                        <div class="checkin-total">
                            累计签到 {{ fmtInt(checkin?.totalDays) }} 天 · 累计获得 {{ fmtPoints(checkin?.totalPoints) }} 积分
                        </div>
                    </div>
                    <div class="checkin-calendar">
                        <div class="checkin-side-title">签到日历</div>
                        <div class="checkin-cal-month">{{ calendarMonthLabel }}</div>
                        <div class="checkin-cal-grid">
                            <span v-for="w in CALENDAR_WEEKDAYS" :key="w" class="checkin-cal-week">{{ w }}</span>
                            <span
                                v-for="cell in calendarCells"
                                :key="cell.key"
                                class="checkin-cal-cell"
                                :class="{
                                    'is-checked': cell.checked,
                                    'is-today': cell.today,
                                    'is-future': cell.future,
                                    'is-blank': !cell.day,
                                }"
                                :title="cell.points != null ? `+${fmtPoints(cell.points)} 积分` : undefined"
                            >{{ cell.day || '' }}</span>
                        </div>
                    </div>
                </div>
            </div>

            <!-- 消耗记录 -->
            <div class="section-block">
                <div class="section-title">消耗记录</div>
                <div class="history-table">
                    <el-table
                        :data="history"
                        v-loading="historyLoading"
                        size="small"
                        empty-text="暂无消耗记录"
                    >
                        <el-table-column label="时间">
                            <template #default="{ row }">{{ fmtTime(row.createdAt) }}</template>
                        </el-table-column>
                        <el-table-column label="类型">
                            <template #default="{ row }">{{ typeLabel(row.requestType) }}</template>
                        </el-table-column>
                        <el-table-column label="产品编码" show-overflow-tooltip>
                            <template #default="{ row }">{{ row.productCode || '—' }}</template>
                        </el-table-column>
                        <el-table-column label="模型" show-overflow-tooltip>
                            <template #default="{ row }">{{ row.modelName || row.modelId || '—' }}</template>
                        </el-table-column>
                        <el-table-column label="Token" align="right">
                            <template #default="{ row }">{{ fmtInt(row.totalTokens) }}</template>
                        </el-table-column>
                        <el-table-column label="积分" align="right">
                            <template #default="{ row }">{{ fmtPoints(row.points) }}</template>
                        </el-table-column>
                        <el-table-column label="耗时" align="right">
                            <template #default="{ row }">{{ fmtLatency(row.latencyMs) }}</template>
                        </el-table-column>
                    </el-table>
                    <div class="history-pagination">
                        <el-pagination
                            background
                            layout="total, prev, pager, next"
                            :total="historyTotal"
                            :page-size="historyPageSize"
                            :current-page="historyPage"
                            @current-change="handleHistoryPageChange"
                        />
                    </div>
                </div>
            </div>
        </div>
    </div>
</template>

<style lang="scss" scoped>
.credits-page {
    height: 100%;
    flex: 1;
    min-height: 0;
    width: 100%;
    display: flex;
    flex-direction: column;
    background: var(--app-white);
    border-radius: var(--app-radius-card);
    overflow: hidden;
}

.page-content {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 20px 20px 16px;
    box-sizing: border-box;
    overflow-y: auto;
}

.credits-header {
    flex-shrink: 0;
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
}

.credits-header-text {
    min-width: 0;
}

.credits-title {
    font-size: 15px;
    font-weight: 600;
    color: var(--app-text);
}

.credits-headline {
    margin-top: 4px;
    font-size: 12px;
    color: var(--app-text-secondary);
}

.section-block {
    flex-shrink: 0;
}

.section-title {
    margin-bottom: 8px;
    font-size: 13px;
    font-weight: 600;
    color: var(--app-text);
}

.stat-grid {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 12px;
}

.stat-card {
    padding: 14px 16px;
    border: 1px solid var(--el-border-color-lighter);
    border-radius: var(--el-border-radius-base);
    background: var(--el-bg-color);
    min-width: 0;
}

.stat-label {
    font-size: 12px;
    color: var(--app-text-secondary);
}

.stat-value {
    margin-top: 4px;
    font-size: 22px;
    font-weight: 600;
    color: var(--app-text);
    font-family: var(--app-code-font-family);
    line-height: 1.3;
}

.stat-card-primary .stat-value {
    color: var(--app-primary);
}

.stat-progress {
    margin-top: 6px;
}

.stat-sub {
    margin-top: 6px;
    font-size: 12px;
    color: var(--app-text-placeholder);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
}

.checkin-card {
    display: flex;
    gap: 24px;
    padding: 14px 16px;
    border: 1px solid var(--el-border-color-lighter);
    border-radius: var(--el-border-radius-base);
    background: var(--el-bg-color);
}

.checkin-main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
}

.checkin-streak {
    display: flex;
    align-items: baseline;
    gap: 6px;
}

.checkin-streak-value {
    font-size: 26px;
    font-weight: 600;
    color: var(--app-primary);
    font-family: var(--app-code-font-family);
}

.checkin-streak-unit {
    font-size: 12px;
    color: var(--app-text-secondary);
}

.checkin-today {
    font-size: 13px;
    color: var(--app-text);
}

.checkin-reward {
    font-weight: 600;
    color: var(--app-primary);
}

.checkin-next-hint {
    font-size: 12px;
    color: var(--app-text-secondary);
}

.checkin-total {
    font-size: 12px;
    color: var(--app-text-placeholder);
}

/* 三列布局：左 奖励规则 / 中 签到主区 / 右 签到日历 */
.checkin-rules {
    flex-shrink: 0;
    width: 168px;
}

.checkin-side-title {
    margin-bottom: 6px;
    font-size: 12px;
    font-weight: 600;
    color: var(--app-text);
}

.checkin-rule-tags {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
}

.checkin-rule-tag {
    border-radius: var(--el-border-radius-base);
}

.checkin-calendar {
    flex-shrink: 0;
    width: 212px;
    padding: 12px;
    border: 1px solid var(--el-border-color-lighter);
    border-radius: var(--el-border-radius-base);
}

.checkin-cal-month {
    margin-bottom: 8px;
    font-size: 12px;
    color: var(--app-text-secondary);
}

.checkin-cal-grid {
    display: grid;
    grid-template-columns: repeat(7, 1fr);
    gap: 4px;
}

.checkin-cal-week {
    text-align: center;
    font-size: 12px;
    color: var(--app-text-placeholder);
}

.checkin-cal-cell {
    aspect-ratio: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: 50%;
    font-size: 12px;
    font-family: var(--app-code-font-family);
    color: var(--app-text-secondary);
}

/* 已签到：主色实心圆 */
.checkin-cal-cell.is-checked {
    background: var(--app-primary);
    color: #fff;
    font-weight: 600;
}

/* 未签到的今天：主色描边；已签到的今天额外加外圈 */
.checkin-cal-cell.is-today:not(.is-checked) {
    box-shadow: inset 0 0 0 1px var(--app-primary);
    color: var(--app-primary);
    font-weight: 600;
}

.checkin-cal-cell.is-today.is-checked {
    outline: 1px solid var(--app-primary);
    outline-offset: 2px;
}

/* 未来日期与空白补位 */
.checkin-cal-cell.is-future:not(.is-checked) {
    color: var(--app-text-placeholder);
}

.checkin-cal-cell.is-blank {
    visibility: hidden;
}

.history-table {
    border: 1px solid var(--el-border-color-lighter);
    border-radius: var(--el-border-radius-base);
    background: var(--el-bg-color);
    overflow: hidden;
}

.history-pagination {
    display: flex;
    justify-content: flex-end;
    padding: 10px 12px;
}
</style>
