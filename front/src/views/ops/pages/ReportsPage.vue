<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import { useRoute } from 'vue-router'
import { ElMessage } from 'element-plus'
import { openPath } from '@tauri-apps/plugin-opener'
import { save } from '@tauri-apps/plugin-dialog'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import {
    FileBarChart,
    FileSpreadsheet,
    FileText,
    Plus,
    RefreshCw,
    TrendingUp,
    Gauge,
    Flame,
    HeartPulse,
    Calendar,
    BellRing,
    Database,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Badge from '../components/Badge.vue'
import MarkdownContent from '../components/MarkdownContent.vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { ReportVo, ReportData } from '@/api/moudels/ops'
import { formatFullTime } from '../meta'
import { parseMetricTime } from '../stores/servers'

const $api = apiList as { ops: typeof opsApi }

type ReportType = 'daily' | 'weekly' | 'monthly' | 'alert' | 'db_alert'
const route = useRoute()

/** 告警分析类报告（服务器 alert / 数据源 db_alert）：自动生成、展示原始告警卡、导出 Markdown */
function isAlertType(t: string): t is 'alert' | 'db_alert' {
    return t === 'alert' || t === 'db_alert'
}

/** 从路由查询参数解析报表类型（告警详情抽屉跳转携带 type=alert） */
function initialType(): ReportType {
    const t = route.query.type
    return t === 'daily' || t === 'weekly' || t === 'monthly' || isAlertType(t as string) ? (t as ReportType) : 'daily'
}

/** 路由携带的日期参数（YYYY-MM-DD），用于定位对应的告警分析报告 */
const dateParam = computed(() => route.query.date as string | undefined)

/** 已处理过的路由 alertId（消费语义：告警详情「分析处理报告」跳转只精确打开一次，
 *  之后手动切页签/列表刷新不再被拉回该告警的报告） */
const handledAlertId = ref<string | null>(null)

const reportType = ref<ReportType>(initialType())

const reportTypeMeta: Record<ReportType, { label: string; desc: string }> = {
    daily: { label: '日报', desc: '每日运营概览' },
    weekly: { label: '周报', desc: '近 7 天运营统计' },
    monthly: { label: '月报', desc: '当月运营统计' },
    alert: { label: '告警分析', desc: '未处理告警分析/处理报告' },
    db_alert: { label: '数据源告警分析', desc: '数据源告警分析/处理报告' },
}

const reports = ref<ReportVo[]>([])
const loading = ref(false)
const activeReport = ref<ReportVo | null>(null)

async function loadList() {
    loading.value = true
    try {
        // 路由携带 alertId（告警详情抽屉「分析处理报告」跳转）且未处理过：
        // 精确反查该告警的最新报告并选中（可能跨页签：服务器 alert / 数据源 db_alert）
        const alertId = route.query.alertId as string | undefined
        if (alertId && alertId !== handledAlertId.value) {
            handledAlertId.value = alertId
            const target = await $api.ops.reportGetByAlert(alertId).catch(() => null)
            if (target) {
                if (isAlertType(target.type) && target.type !== reportType.value) {
                    // 切到对应页签（watch 会触发列表重载；activeReport 在列表中则保持选中）
                    reportType.value = target.type
                }
                reports.value = await $api.ops.reportList(reportType.value, 30)
                if (!reports.value.some((r) => r.id === target.id)) {
                    reports.value.unshift(target)
                }
                activeReport.value = target
                return
            }
            // 该告警尚未生成报告（排查未完成/失败）：回落下方常规列表逻辑
        }
        reports.value = await $api.ops.reportList(reportType.value, 30)
        // 自动选中最新一条；存在路由日期参数时优先定位当日报告（告警分析报告按日生成）
        if (reports.value.length && !reports.value.some((r) => r.id === activeReport.value?.id)) {
            const target = reports.value.find((r) => r.periodStart === dateParam.value) ?? reports.value[0]
            await selectReport(target)
        } else if (!reports.value.length) {
            activeReport.value = null
        }
    } catch {
        reports.value = []
    } finally {
        loading.value = false
    }
}

async function selectReport(r: ReportVo) {
    try {
        activeReport.value = await $api.ops.reportGet(r.id)
    } catch {
        activeReport.value = r
    }
}

/* ---------- 手动生成（日报 / 周报 / 月报；告警分析报告由排查完成后自动生成，无手动入口） ---------- */
const genOpen = ref(false)
const genDate = ref('')
const genLoading = ref(false)

function openGenerate() {
    const d = new Date()
    genDate.value = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
    genOpen.value = true
}

async function submitGenerate() {
    if (!genDate.value) {
        ElMessage.warning('请选择日期')
        return
    }
    genLoading.value = true
    try {
        const po = await $api.ops.reportGenerate(reportType.value, genDate.value)
        ElMessage.success('报表已生成')
        genOpen.value = false
        await loadList()
        await selectReport(po)
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        genLoading.value = false
    }
}

/* ---------- 导出 Excel ---------- */
const exporting = ref(false)

async function exportExcel(r: ReportVo) {
    exporting.value = true
    try {
        const filePath = await $api.ops.reportExportExcel(r.id)
        ElMessage.success('已导出 Excel')
        // 调用系统打开
        try {
            await openPath(filePath)
        } catch {
            ElMessage.info(`文件已保存：${filePath}`)
        }
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        exporting.value = false
    }
}

/* ---------- 导出 Markdown（告警分析报告内容） ---------- */
const exportingMd = ref(false)

async function exportMarkdown(r: ReportVo) {
    const savePath = await save({
        title: '导出 Markdown',
        defaultPath: `report_${r.type}_${r.periodStart}_${r.id.slice(0, 8)}.md`,
        filters: [{ name: 'Markdown', extensions: ['md'] }],
    })
    if (!savePath) return // 用户取消
    exportingMd.value = true
    try {
        const filePath = await $api.ops.reportExportMarkdown(r.id, savePath)
        ElMessage.success('已导出 Markdown')
        // 调用系统打开
        try {
            await openPath(filePath)
        } catch {
            ElMessage.info(`文件已保存：${filePath}`)
        }
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        exportingMd.value = false
    }
}

/* ---------- 报表数据视图 ---------- */
const data = computed<ReportData | null>(() => activeReport.value?.data ?? null)

/** 告警趋势排序后的数组 */
const alertTrendArr = computed(() => {
    if (!data.value?.alertTrend) return []
    return Object.entries(data.value.alertTrend)
        .map(([day, count]) => ({ day, count }))
        .sort((a, b) => a.day.localeCompare(b.day))
})

const trendMax = computed(() => Math.max(1, ...alertTrendArr.value.map((x) => x.count)))

const slaSorted = computed(() =>
    [...(data.value?.sla ?? [])].sort((a, b) => a.availability - b.availability)
)

/** 数据库指标区块（日报/周报/月报；旧报表无此字段则不展示） */
const dbMetrics = computed(() => data.value?.databaseMetrics ?? null)

/** 可空指标格式化：null（周期内未采集）→ '-'，数值保留原样（后端已两位小数） */
function fmtMetric(v: number | null | undefined): string {
    return v == null ? '-' : String(v)
}

/* ---------- 告警分析报告：原始告警内容 ---------- */
/** 告警级别元数据 */
const levelMeta: Record<string, { label: string; tone: 'danger' | 'warn' | 'info' }> = {
    critical: { label: '严重', tone: 'danger' },
    warning: { label: '警告', tone: 'warn' },
    info: { label: '提示', tone: 'info' },
}

/** 来源告警列表（详情接口反查附上的原始告警内容） */
const alertSources = computed(() => data.value?.alerts ?? [])

/** 后端 analyze_status 为自由字符串，非法值回退 pending，避免徽标映射失败 */
function toAlertStatus(v: string | undefined): 'pending' | 'analyzing' | 'done' | 'failed' | 'skipped' {
    return v === 'analyzing' || v === 'done' || v === 'failed' || v === 'skipped' ? v : 'pending'
}

let unlistenReportGenerated: UnlistenFn | undefined
onMounted(async () => {
    await loadList()
    // 告警分析报告后台生成完成后刷新列表
    unlistenReportGenerated = await listen('ops_alert_report_generated', () => {
        loadList().catch(() => {})
    })
})
onUnmounted(() => {
    unlistenReportGenerated?.()
})
watch(reportType, () => loadList())
// 路由查询参数变化（从告警详情抽屉跳转携带 type/date/alertId）时同步切换报表类型并刷新定位
watch(
    () => [route.query.type, route.query.alertId],
    () => {
        const next = initialType()
        if (next !== reportType.value) {
            reportType.value = next
        } else {
            loadList()
        }
    }
)

function fmtPct(n: number): string {
    return `${(n * 100).toFixed(2)}%`
}

/** 报表创建时间（后端 UTC "YYYY-MM-DD HH:MM:SS"）→ 本地时区展示 */
function fmtCreatedAt(v?: string): string {
    return v ? formatFullTime(parseMetricTime(v)) : '-'
}
</script>

<template>
  <div class="reports-page">
    <PageHeader
      eyebrow="// reports"
      title="报表中心"
      subtitle="运营日报 / 周报 / 月报，含 SLA、告警趋势与操作热度"
    >
      <template #actions>
        <button class="ops-btn-ghost header-btn" :disabled="loading" @click="loadList">
          <RefreshCw :size="14" />
          刷新
        </button>
        <button
          v-if="!isAlertType(reportType)"
          class="ops-btn-primary header-btn"
          :disabled="genLoading"
          @click="openGenerate"
        >
          <Plus :size="14" />
          生成报表
        </button>
      </template>
    </PageHeader>

    <!-- 报表类型切换 -->
    <div class="ops-card type-bar">
      <button
        v-for="(meta, key) in reportTypeMeta"
        :key="key"
        class="type-tab"
        :class="{ 'type-tab--active': reportType === key }"
        @click="reportType = key as ReportType"
      >
        <FileBarChart :size="14" />
        <span>{{ meta.label }}</span>
        <span class="ops-mono-tag type-tab-desc">{{ meta.desc }}</span>
      </button>
    </div>

    <div class="reports-layout">
      <!-- 报表列表 -->
      <aside class="ops-card report-list-card">
        <div class="card-head">
          <div class="card-head-left">
            <Calendar :size="14" class="ops-tone-accent" />
            <span class="ops-mono card-title">历史报表</span>
          </div>
          <span class="ops-mono-tag ops-text-faint">{{ reports.length }} 份</span>
        </div>
        <div v-if="loading" class="empty-row">加载中…</div>
        <div v-else-if="!reports.length" class="empty-row">
           {{ isAlertType(reportType) ? `暂无${reportTypeMeta[reportType].label}报告，有告警排查完成后自动生成` : `暂无${reportTypeMeta[reportType].label}，点击「生成报表」` }}
        </div>
        <div v-else class="report-list">
          <button
            v-for="r in reports"
            :key="r.id"
            class="report-item"
            :class="{ 'report-item--active': activeReport?.id === r.id }"
            @click="selectReport(r)"
          >
            <div class="ops-mono report-item-period">
              {{ isAlertType(r.type) ? fmtCreatedAt(r.createdAt) : r.periodStart }}
            </div>
            <div class="ops-mono-tag report-item-meta">
              {{ isAlertType(r.type) ? reportTypeMeta[r.type as ReportType]?.label : (r.periodStart === r.periodEnd ? r.periodEnd : `${r.periodStart} ~ ${r.periodEnd}`) }}
            </div>
            <div class="ops-mono-tag ops-text-faint report-item-time">
              {{ isAlertType(r.type) ? r.periodStart : fmtCreatedAt(r.createdAt) }}
            </div>
          </button>
        </div>
      </aside>

      <!-- 报表详情 -->
      <main class="ops-card report-detail-card">
        <div v-if="!activeReport" class="empty-row">请从左侧选择一份报表查看详情</div>
        <template v-else>
          <div class="card-head detail-head">
            <div class="card-head-left">
              <FileBarChart :size="15" class="ops-tone-accent" />
              <span class="ops-mono card-title">{{ reportTypeMeta[activeReport.type as ReportType]?.label ?? activeReport.type }}</span>
              <span class="ops-mono-tag ops-text-faint">{{ activeReport.periodStart }} ~ {{ activeReport.periodEnd }}</span>
            </div>
            <button
              v-if="!isAlertType(activeReport.type)"
              class="ops-btn-primary header-btn"
              :disabled="exporting"
              @click="exportExcel(activeReport)"
            >
              <FileSpreadsheet :size="14" />
              导出 Excel
            </button>
            <button
              v-else
              class="ops-btn-primary header-btn"
              :disabled="exportingMd"
              @click="exportMarkdown(activeReport)"
            >
              <FileText :size="14" />
              导出 Markdown
            </button>
          </div>

          <div v-if="!data" class="empty-row">报表数据为空</div>
          <div v-else class="report-detail-body">
            <!-- 告警分析报告内容（服务器 alert / 数据源 db_alert） -->
            <section v-if="isAlertType(activeReport.type)" class="detail-section">
              <!-- 原始告警 -->
              <template v-if="alertSources.length">
                <div class="ops-mono-tag detail-section-label">
                  <BellRing :size="13" />
                  原始告警
                </div>
                <div class="alert-source-list">
                  <div v-for="a in alertSources" :key="a.id" class="ops-card alert-source-item">
                    <div class="alert-source-head">
                      <span class="ops-mono alert-source-level" :class="`alert-source-level--${levelMeta[a.level]?.tone ?? 'info'}`">
                        {{ levelMeta[a.level]?.label ?? a.level }}
                      </span>
                      <Badge kind="alert" :value="toAlertStatus(a.analyzeStatus)" />
                      <span
                        class="resolved-tag"
                        :class="a.resolved === 1 ? '' : 'resolved-tag--open'"
                      >{{ a.resolved === 1 ? '已恢复' : '未恢复' }}</span>
                    </div>
                    <div class="ops-mono alert-source-meta">
                      {{ a.serverName }}{{ a.serverIp ? `（${a.serverIp}）` : '' }}<template v-if="activeReport.type === 'db_alert' && (a.dbType || a.database)">（{{ [a.dbType, a.database].filter(Boolean).join(' · ') }}）</template> · {{ fmtCreatedAt(a.createTime) }}
                    </div>
                    <div class="detail-message">{{ a.message }}</div>
                  </div>
                </div>
              </template>

              <!-- 分析结果 -->
              <template v-if="data.content">
                <div class="ops-mono-tag detail-section-label">
                  <FileText :size="13" />
                  分析结果
                </div>
                <div class="alert-report-body">
                  <MarkdownContent :markdown="data.content" />
                </div>
              </template>
            </section>

            <!-- 概览 -->
            <section v-if="data.overview" class="detail-section">
              <div class="ops-mono-tag detail-section-label">
                <Gauge :size="13" />
                运营概览
              </div>
              <div class="overview-grid">
                <div class="ops-card overview-item">
                  <div class="ops-mono-tag overview-label">服务器总数</div>
                  <div class="ops-mono overview-value">{{ data.overview.serverTotal }}</div>
                </div>
                <div class="ops-card overview-item">
                  <div class="ops-mono-tag overview-label">在线数</div>
                  <div class="ops-mono overview-value ops-tone-ok">{{ data.overview.onlineCount }}</div>
                </div>
                <div class="ops-card overview-item">
                  <div class="ops-mono-tag overview-label">在线率</div>
                  <div class="ops-mono overview-value">{{ fmtPct(data.overview.onlineRate) }}</div>
                </div>
                <div class="ops-card overview-item">
                  <div class="ops-mono-tag overview-label">告警总数</div>
                  <div class="ops-mono overview-value ops-tone-warn">{{ data.overview.alertTotal }}</div>
                </div>
                <div class="ops-card overview-item">
                  <div class="ops-mono-tag overview-label">操作总数</div>
                  <div class="ops-mono overview-value ops-tone-accent">{{ data.overview.operationTotal }}</div>
                </div>
              </div>
            </section>

            <!-- 告警趋势 -->
            <section v-if="alertTrendArr.length" class="detail-section">
              <div class="ops-mono-tag detail-section-label">
                <TrendingUp :size="13" />
                告警趋势
              </div>
              <div class="trend-chart">
                <div v-for="t in alertTrendArr" :key="t.day" class="trend-bar-col" :title="`${t.day}: ${t.count} 次`">
                  <div class="trend-bar" :style="{ height: (t.count / trendMax * 100) + '%' }" />
                  <span class="ops-mono-tag trend-bar-label">{{ t.day.slice(5) }}</span>
                </div>
              </div>
            </section>

            <!-- SLA 统计 -->
            <section v-if="slaSorted.length" class="detail-section">
              <div class="ops-mono-tag detail-section-label">
                <Gauge :size="13" />
                SLA 可用率统计
              </div>
              <table class="report-table">
                <thead>
                  <tr>
                    <th class="ops-mono-tag">服务器</th>
                    <th class="ops-mono-tag">可用率</th>
                    <th class="ops-mono-tag">告警数</th>
                    <th class="ops-mono-tag">MTTR(分钟)</th>
                  </tr>
                </thead>
                <tbody>
                  <tr v-for="s in slaSorted" :key="s.serverId">
                    <td class="ops-mono">{{ s.serverName }}</td>
                    <td>
                      <span
                        class="sla-badge"
                        :class="s.availability >= 0.99 ? 'sla-badge--ok' : s.availability >= 0.95 ? 'sla-badge--warn' : 'sla-badge--danger'"
                      >{{ fmtPct(s.availability) }}</span>
                    </td>
                    <td class="ops-mono cell-muted">{{ s.alertCount }}</td>
                    <td class="ops-mono cell-muted">{{ s.mttrMin != null ? Math.round(s.mttrMin) : '-' }}</td>
                  </tr>
                </tbody>
              </table>
            </section>

            <!-- 数据库指标 -->
            <section v-if="dbMetrics" class="detail-section">
              <div class="ops-mono-tag detail-section-label">
                <Database :size="13" />
                数据库指标
              </div>
              <div class="overview-grid">
                <div class="ops-card overview-item">
                  <div class="ops-mono-tag overview-label">数据源总数</div>
                  <div class="ops-mono overview-value">{{ dbMetrics.datasourceTotal }}</div>
                </div>
                <div class="ops-card overview-item">
                  <div class="ops-mono-tag overview-label">在线数</div>
                  <div class="ops-mono overview-value ops-tone-ok">{{ dbMetrics.onlineCount }}</div>
                </div>
                <div class="ops-card overview-item">
                  <div class="ops-mono-tag overview-label">数据库告警</div>
                  <div class="ops-mono overview-value ops-tone-warn">{{ dbMetrics.alertTotal }}</div>
                </div>
              </div>
              <div v-if="dbMetrics.datasources.length" class="db-table-wrap">
                <table class="report-table">
                  <thead>
                    <tr>
                      <th class="ops-mono-tag">数据源</th>
                      <th class="ops-mono-tag">类型 / 库</th>
                      <th class="ops-mono-tag">状态</th>
                      <th class="ops-mono-tag">平均QPS</th>
                      <th class="ops-mono-tag">峰值QPS</th>
                      <th class="ops-mono-tag">慢查询峰值</th>
                      <th class="ops-mono-tag">连接使用率峰值%</th>
                      <th class="ops-mono-tag">缓冲池命中率%</th>
                      <th class="ops-mono-tag">主从延迟峰值s</th>
                      <th class="ops-mono-tag">死锁峰值</th>
                      <th class="ops-mono-tag">数据大小MB</th>
                      <th class="ops-mono-tag">告警数</th>
                    </tr>
                  </thead>
                  <tbody>
                    <tr v-for="d in dbMetrics.datasources" :key="d.datasourceId">
                      <td class="ops-mono">{{ d.name }}</td>
                      <td class="ops-mono cell-muted">
                        {{ [d.dbType, d.database].filter(Boolean).join(' / ') || '-' }}
                      </td>
                      <td>
                        <span :class="d.status === 'online' ? 'ops-tone-ok' : 'ops-tone-warn'" class="ops-mono">
                          {{ d.status === 'online' ? '在线' : '离线' }}
                        </span>
                      </td>
                      <td class="ops-mono cell-muted">{{ fmtMetric(d.avgQps) }}</td>
                      <td class="ops-mono cell-muted">{{ fmtMetric(d.maxQps) }}</td>
                      <td class="ops-mono cell-muted">{{ fmtMetric(d.slowQueriesMax) }}</td>
                      <td class="ops-mono cell-muted">{{ fmtMetric(d.connUsedPctMax) }}</td>
                      <td class="ops-mono cell-muted">{{ fmtMetric(d.bufferPoolHitRatioAvg) }}</td>
                      <td class="ops-mono cell-muted">{{ fmtMetric(d.replLagSecMax) }}</td>
                      <td class="ops-mono cell-muted">{{ fmtMetric(d.deadlocksMax) }}</td>
                      <td class="ops-mono cell-muted">{{ fmtMetric(d.dataSizeMb) }}</td>
                      <td class="ops-mono" :class="d.alertCount > 0 ? 'ops-tone-warn' : 'cell-muted'">{{ d.alertCount }}</td>
                    </tr>
                  </tbody>
                </table>
              </div>
              <div v-else class="ops-mono-tag ops-text-faint heat-empty">暂无数据源</div>
            </section>

            <!-- 操作热度 -->
            <section v-if="data.operationHeat" class="detail-section">
              <div class="ops-mono-tag detail-section-label">
                <Flame :size="13" />
                操作热度
              </div>
              <div class="heat-grid">
                <div class="ops-card heat-block">
                  <div class="ops-mono-tag heat-block-title">TOP 命令</div>
                  <div v-if="!data.operationHeat.topCommands.length" class="ops-mono-tag ops-text-faint heat-empty">暂无数据</div>
                  <div v-else class="heat-list">
                    <div v-for="(c, i) in data.operationHeat.topCommands" :key="i" class="heat-row">
                      <span class="ops-mono heat-rank">{{ i + 1 }}</span>
                      <code class="ops-mono heat-cmd">{{ c.command }}</code>
                      <span class="ops-mono-tag heat-count">{{ c.count }} 次</span>
                    </div>
                  </div>
                </div>
                <div class="ops-card heat-block">
                  <div class="ops-mono-tag heat-block-title">告警最多服务器</div>
                  <div v-if="!data.operationHeat.topAlertServers.length" class="ops-mono-tag ops-text-faint heat-empty">暂无数据</div>
                  <div v-else class="heat-list">
                    <div v-for="(s, i) in data.operationHeat.topAlertServers" :key="i" class="heat-row">
                      <span class="ops-mono heat-rank">{{ i + 1 }}</span>
                      <span class="ops-mono heat-cmd heat-cmd--name">{{ s.serverName }}</span>
                      <span class="ops-mono-tag heat-count ops-tone-warn">{{ s.alertCount }} 次</span>
                    </div>
                  </div>
                </div>
              </div>
            </section>

            <!-- 健康度排行 -->
            <section v-if="data.healthRanking?.length" class="detail-section">
              <div class="ops-mono-tag detail-section-label">
                <HeartPulse :size="13" />
                健康度排行
              </div>
              <div class="health-grid">
                <div v-for="(h, i) in data.healthRanking" :key="h.serverId" class="ops-card health-item">
                  <span class="ops-mono health-rank">#{{ i + 1 }}</span>
                  <span class="ops-mono health-name">{{ h.serverName }}</span>
                  <span
                    class="health-score"
                    :class="h.healthScore >= 80 ? 'health-score--ok' : h.healthScore >= 60 ? 'health-score--warn' : 'health-score--danger'"
                  >{{ h.healthScore.toFixed(1) }}</span>
                  <span class="ops-mono-tag ops-text-faint">告警 {{ h.alertCount }}</span>
                </div>
              </div>
            </section>
          </div>
        </template>
      </main>
    </div>

    <!-- 生成报表弹窗 -->
    <div v-if="genOpen" class="gen-mask" @click="genOpen = false">
      <div class="ops-card gen-modal" @click.stop>
        <div class="card-head">
          <div class="card-head-left">
            <Plus :size="15" class="ops-tone-accent" />
            <span class="ops-mono card-title">生成{{ reportTypeMeta[reportType].label }}</span>
          </div>
          <button class="head-icon-btn" @click="genOpen = false">✕</button>
        </div>
        <div class="gen-body">
          <div class="ops-mono-tag ops-text-faint gen-hint">
            指定一个日期作为报表周期终点；{{ reportTypeMeta[reportType].desc }}
          </div>
          <div>
            <label class="ops-mono-tag form-label">日期</label>
            <input v-model="genDate" type="date" class="ops-input ops-mono form-input" />
          </div>
          <div class="gen-actions">
            <button class="ops-btn-ghost header-btn" @click="genOpen = false">取消</button>
            <button class="ops-btn-primary header-btn" :disabled="genLoading" @click="submitGenerate">
              {{ genLoading ? '生成中…' : '生成' }}
            </button>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped lang="scss">
.reports-page {
  display: flex;
  flex-direction: column;
  gap: 16px;
  height: 100%;
  min-height: 0;
  overflow: hidden;
}

.header-btn {
  height: 36px;
  padding: 0 12px;
  font-size: 12px;
}

.type-bar {
  display: flex;
  gap: 8px;
  padding: 8px;
}

.type-tab {
  display: flex;
  align-items: center;
  gap: 8px;
  border: 1px solid transparent;
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 8px 14px;
  font-size: 13px;
  color: var(--app-text-soft);
  cursor: pointer;
  transition: all 0.2s;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }

  &--active {
    background: rgba(var(--app-accent-rgb), 0.1);
    color: var(--app-accent);
    border-color: rgba(var(--app-accent-rgb), 0.25);
  }
}

.type-tab-desc {
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.reports-layout {
  display: flex;
  gap: 16px;
  align-items: stretch;
  flex: 1;
  min-height: 0;
}

.report-list-card {
  width: 280px;
  flex-shrink: 0;
  display: flex;
  flex-direction: column;
  min-height: 0;
  overflow: hidden;
}

.report-detail-card {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid var(--app-line-dark);
  padding: 12px 20px;
  flex-shrink: 0;
}

.card-head-left {
  display: flex;
  align-items: center;
  gap: 8px;
}

.card-title {
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
}

.empty-row {
  padding: 48px 16px;
  text-align: center;
  font-size: 14px;
  color: var(--app-text-secondary);
}

.report-list {
  flex: 1;
  overflow-y: auto;
  padding: 8px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.report-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  border: 1px solid transparent;
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 10px 12px;
  text-align: left;
  cursor: pointer;
  transition: all 0.15s;

  &:hover {
    background: var(--app-bg-hover);
  }

  &--active {
    background: rgba(var(--app-accent-rgb), 0.1);
    border-color: rgba(var(--app-accent-rgb), 0.25);
  }
}

.report-item-period {
  font-size: 13px;
  font-weight: 600;
  color: var(--app-text);
}

.report-item-meta {
  color: var(--app-text-secondary);
}

.report-item-time {
  font-size: 12px;
}

.detail-head {
  position: sticky;
  top: 0;
  z-index: 1;
  background: var(--app-white);
}

.report-detail-body {
  flex: 1;
  min-height: 0;
  padding: 20px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 24px;
}

.detail-section {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.detail-section-label {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 13px;
  font-weight: 600;
  color: var(--app-text);
}

.alert-report-body {
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-bg-muted);
  padding: 16px;
}

/* 告警分析报告：原始告警内容 */
.alert-source-list {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.alert-source-item {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 14px 16px;
}

.alert-source-head {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.alert-source-level {
  border-radius: var(--app-radius-xs);
  border: 1px solid;
  padding: 2px 6px;
  font-size: 12px;
  font-weight: 600;
  white-space: nowrap;

  &--danger {
    color: var(--app-danger);
    background: rgba(var(--app-danger-rgb), 0.1);
    border-color: rgba(var(--app-danger-rgb), 0.4);
  }
  &--warn {
    color: var(--app-warning);
    background: rgba(var(--app-warning-rgb), 0.1);
    border-color: rgba(var(--app-warning-rgb), 0.4);
  }
  &--info {
    color: var(--app-info);
    background: rgba(var(--app-info-rgb), 0.1);
    border-color: rgba(var(--app-info-rgb), 0.3);
  }
}

.resolved-tag {
  border-radius: var(--app-radius-xs);
  border: 1px solid;
  padding: 2px 6px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-success);
  background: rgba(var(--app-success-rgb), 0.1);
  border-color: rgba(var(--app-success-rgb), 0.3);

  &--open {
    color: var(--app-warning);
    background: rgba(var(--app-warning-rgb), 0.1);
    border-color: rgba(var(--app-warning-rgb), 0.4);
  }
}

.alert-source-meta {
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.detail-message {
  border-left: 2px solid var(--app-line-dark);
  padding-left: 8px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text);
  white-space: pre-wrap;
  word-break: break-word;
}

.overview-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(140px, 1fr));
  gap: 12px;
}

.overview-item {
  padding: 14px;
}

.overview-label {
  color: var(--app-text-tertiary);
}

.overview-value {
  margin-top: 6px;
  font-size: 22px;
  font-weight: 700;
  color: var(--app-text);
}

.trend-chart {
  display: flex;
  align-items: flex-end;
  gap: 4px;
  height: 160px;
  padding: 12px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-bg-muted);
}

.trend-bar-col {
  display: flex;
  height: 100%;
  min-width: 0;
  flex: 1;
  flex-direction: column;
  align-items: center;
  justify-content: flex-end;
  gap: 4px;
}

.trend-bar {
  width: 100%;
  max-width: 28px;
  border-radius: 3px 3px 0 0;
  background: rgba(var(--app-warning-rgb), 0.7);
  transition: background 0.2s;

  &:hover {
    background: var(--app-warning);
  }
}

.trend-bar-label {
  flex-shrink: 0;
  color: var(--app-text-tertiary);
  font-size: 9px;
}

.db-table-wrap {
  overflow-x: auto;
}

.db-table-wrap .report-table {
  min-width: 900px;
}

.report-table {
  width: 100%;
  font-size: 13px;
  border-collapse: collapse;
  th {
    border-bottom: 1px solid var(--app-line-dark);
    padding: 10px 12px;
    text-align: left;
    color: var(--app-text-secondary);
  }

  td {
    padding: 10px 12px;
    border-bottom: 1px solid var(--app-line);
  }

  tbody tr:last-child td {
    border-bottom: none;
  }
}

.cell-muted {
  color: var(--app-text-secondary);
}

.sla-badge {
  display: inline-flex;
  padding: 2px 8px;
  border-radius: 3px;
  font-family: var(--app-code-font-family, monospace);
  font-size: 12px;
  font-weight: 600;

  &--ok {
    background: rgba(var(--app-ok-rgb, 34, 197, 94), 0.12);
    color: rgb(var(--app-ok-rgb, 34, 197, 94));
  }
  &--warn {
    background: rgba(var(--app-warning-rgb), 0.12);
    color: var(--app-warning);
  }
  &--danger {
    background: rgba(var(--app-danger-rgb, 239, 68, 68), 0.12);
    color: rgb(var(--app-danger-rgb, 239, 68, 68));
  }
}

.heat-grid {
  display: grid;
  grid-template-columns: 1fr;
  gap: 12px;

  @media (min-width: 700px) {
    grid-template-columns: repeat(2, 1fr);
  }
}

.heat-block {
  padding: 14px;
}

.heat-block-title {
  margin-bottom: 10px;
  color: var(--app-text-secondary);
}

.heat-empty {
  padding: 16px 0;
  text-align: center;
}

.heat-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.heat-row {
  display: flex;
  align-items: center;
  gap: 10px;
}

.heat-rank {
  display: inline-grid;
  place-items: center;
  width: 22px;
  height: 22px;
  border-radius: 50%;
  background: rgba(var(--app-accent-rgb), 0.1);
  color: var(--app-accent);
  font-size: 12px;
  font-weight: 700;
  flex-shrink: 0;
}

.heat-cmd {
  flex: 1;
  min-width: 0;
  font-size: 12px;
  color: var(--app-accent);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;

  &--name {
    color: var(--app-text);
  }
}

.heat-count {
  flex-shrink: 0;
  color: var(--app-text-tertiary);
}

.health-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
  gap: 10px;
}

.health-item {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 12px 14px;
}

.health-rank {
  font-size: 12px;
  font-weight: 700;
  color: var(--app-text-tertiary);
}

.health-name {
  flex: 1;
  min-width: 0;
  font-size: 13px;
  color: var(--app-text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.health-score {
  font-family: var(--app-code-font-family, monospace);
  font-size: 16px;
  font-weight: 700;

  &--ok { color: rgb(var(--app-ok-rgb, 34, 197, 94)); }
  &--warn { color: var(--app-warning); }
  &--danger { color: rgb(var(--app-danger-rgb, 239, 68, 68)); }
}

.head-icon-btn {
  display: inline-grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: transparent;
  color: var(--app-text-secondary);
  cursor: pointer;

  &:hover {
    color: var(--app-text);
  }
}

.gen-mask {
  position: fixed;
  inset: 0;
  z-index: 1000;
  display: grid;
  place-items: center;
  background: rgba(0, 0, 0, 0.45);
  padding: 24px;
}

.gen-modal {
  width: 100%;
  max-width: 420px;
}

.gen-body {
  padding: 20px;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.gen-hint {
  line-height: 1.6;
}

.form-label {
  display: block;
  margin-bottom: 6px;
  color: var(--app-text-secondary);
}

.form-input {
  width: 100%;
}

.gen-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}

@media (max-width: 900px) {
  .reports-layout {
    flex-direction: column;
  }
  .report-list-card {
    width: 100%;
    max-height: 240px;
  }
}
</style>