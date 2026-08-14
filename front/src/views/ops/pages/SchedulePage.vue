<script setup lang="ts">
import { ref, onMounted, type Component } from 'vue'
import { ElMessage } from 'element-plus'
import {
    Search,
    Plus,
    Trash2,
    CalendarClock,
    Zap,
    Activity,
    HardDrive,
    MemoryStick,
    Database,
    ShieldCheck,
    ShieldAlert,
    Archive,
    FileCog,
    Cpu,
    Container,
    FileText,
    Cog,
    Eye,
    Lock,
    Gauge,
    BarChart3,
    TrendingUp,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Modal from '../components/Modal.vue'
import CronPicker from '../components/CronPicker.vue'
import { useOpsScheduleStore } from '../stores/schedule'
import { formatTime, formatFullTime } from '../meta'
import type { ScheduleTask } from '../types'

const store = useOpsScheduleStore()
const modalOpen = ref(false)

onMounted(() => {
    store.init().catch(() => ElMessage.error('自动化任务加载失败'))
})

const form = ref({
    name: '',
    description: '',
    cronExpression: '',
    taskContent: '',
})

interface ScheduleTemplate {
    id: string
    name: string
    description: string
    cronExpression: string
    taskContent: string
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
        name: '磁盘空间检查',
        description: '每小时检查磁盘使用率，超过 85% 时告警并列出占用最大的目录。',
        cronExpression: '0 * * * *',
        taskContent: '检查各服务器磁盘使用率，超过 85% 写入告警，并列出占用空间最大的目录与文件',
        icon: HardDrive,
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
        name: '慢查询巡检',
        description: '每天 08:00 汇总数据库慢查询日志，输出 Top 10 慢 SQL 与优化建议。',
        cronExpression: '0 8 * * *',
        taskContent: '检查数据库慢查询日志，汇总出现频率最高的 Top 10 慢 SQL，给出索引与语句优化建议',
        icon: Database,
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
        name: 'CPU 负载监控',
        description: '每 30 分钟采样 CPU 负载，持续超阈值时抓取进程快照并告警。',
        cronExpression: '*/30 * * * *',
        taskContent: '采样 CPU 负载，连续超阈值时抓取 CPU 占用最高的进程快照，写入告警并分析原因',
        icon: Cpu,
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
        name: t.name,
        description: t.description,
        cronExpression: t.cronExpression,
        taskContent: t.taskContent,
    }
    modalOpen.value = true
}

// ─── 系统内置任务（后端引擎驱动，只读展示，不可编辑）────────────
interface BuiltinTask {
    id: string
    name: string
    schedule: string
    description: string
    detail: string
    icon: Component
}

const builtinTasks: BuiltinTask[] = [
    {
        id: 'b1',
        name: '服务器指标采样',
        schedule: '每 60 秒',
        description: '采集非离线服务器的 CPU、内存、磁盘等核心指标。',
        detail: '由后端指标采集器驱动，采样结果写入时序库，作为仪表盘、趋势与告警的数据源；采样间隔可通过系统配置 opsCollectIntervalSec 调整（10–3600 秒）。',
        icon: Gauge,
    },
    {
        id: 'b2',
        name: '指标聚合',
        schedule: '每小时整点 + 每天 00:05',
        description: '采样明细聚合为小时级与日级数据，供趋势分析与报表使用。',
        detail: '每小时将采样明细聚合为小时级数据，每天 00:05 聚合日级数据并执行保留清理：采样明细保留 24 小时、小时级数据保留 30 天、日级数据保留 1 年。',
        icon: BarChart3,
    },
    {
        id: 'b3',
        name: '智能预测',
        schedule: '每天一次',
        description: '基于聚合时序进行容量与趋势预测，输出容量建议。',
        detail: '预测引擎每天运行一次，基于日级聚合数据输出磁盘容量等预测结果，并自动清理过期的预测数据。',
        icon: TrendingUp,
    },
    {
        id: 'b4',
        name: '运维报表生成',
        schedule: '日报 00:05 / 周报 周一 00:10 / 月报 每月 1 日 00:15',
        description: '自动生成日、周、月运维报表，可在报表中心查看。',
        detail: '报表引擎每 10 分钟检查一次生成时点，到点自动生成对应周期报表；应用启动时会自动补生成最近一份日报。',
        icon: FileText,
    },
]

const detailTask = ref<BuiltinTask | null>(null)

async function submitAdd() {
    if (!form.value.name.trim() || !form.value.cronExpression.trim() || !form.value.taskContent.trim()) {
        ElMessage.warning('请填写任务名称、执行周期与任务内容')
        return
    }
    try {
        await store.add({ ...form.value })
        modalOpen.value = false
        form.value = { name: '', description: '', cronExpression: '', taskContent: '' }
    } catch {
    /* 保存失败保持弹窗 */
    }
}

async function removeTask(t: ScheduleTask) {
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

    <!-- 系统内置任务：只读展示，点击查看详情 -->
    <div class="tpl-section builtin-section">
      <div class="tpl-head">
        <Cog :size="14" class="ops-tone-accent" />
        <span class="tpl-title">系统内置任务</span>
        <span class="ops-mono-tag ops-text-faint">系统级周期任务，只读不可编辑</span>
      </div>
      <div class="tpl-grid">
        <button
          v-for="t in builtinTasks"
          :key="t.id"
          class="tpl-card tpl-card--builtin"
          @click="detailTask = t"
        >
          <span class="tpl-icon">
            <component :is="t.icon" :size="16" :stroke-width="1.75" />
          </span>
          <span class="tpl-meta">
            <span class="tpl-name">
              {{ t.name }}
              <span class="builtin-tag">内置</span>
            </span>
            <span class="tpl-desc">{{ t.schedule }} · {{ t.description }}</span>
          </span>
          <span class="builtin-view">
            <Eye :size="13" />
            详情
          </span>
        </button>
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
                    <div class="task-name">{{ t.name }}</div>
                    <div class="task-desc">{{ t.description }}</div>
                  </div>
                </div>
              </td>
              <td class="ops-mono cron-cell">{{ t.cronExpression }}</td>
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

    <!-- 新增弹窗 -->
    <Modal :open="modalOpen" title="新增自动化任务" width="560px" @close="modalOpen = false">
      <div class="form-stack">
        <div>
          <label class="ops-mono-tag form-label">任务名称</label>
          <input v-model="form.name" class="ops-input ops-mono form-input" placeholder="凌晨服务巡检" />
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
        <div class="form-tip">
          <CalendarClock :size="13" class="tip-icon" />
          任务由运维智能体按时触发，仅针对已纳管的远程服务器做监控分析与指标采集（不监控本机）；发现服务异常会自动写入告警并排查原因。
        </div>
        <div class="form-actions">
          <button class="ops-btn-ghost header-btn" @click="modalOpen = false">取消</button>
          <button class="ops-btn-primary header-btn" @click="submitAdd">保存</button>
        </div>
      </div>
    </Modal>

    <!-- 系统内置任务详情弹窗（只读） -->
    <Modal :open="!!detailTask" :title="detailTask?.name ?? '任务详情'" width="480px" @close="detailTask = null">
      <div v-if="detailTask" class="detail-stack">
        <div class="detail-row">
          <span class="ops-mono-tag detail-label">执行周期</span>
          <span class="detail-value">{{ detailTask.schedule }}</span>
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
          系统内置任务由后端引擎驱动，只读不可编辑、不可删除。
        </div>
      </div>
    </Modal>
  </div>
</template>

<style scoped lang="scss">
.header-btn {
  height: 36px;
  padding: 0 12px;
  font-size: 12px;
  display: inline-flex;
  align-items: center;
  gap: 6px;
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

.tpl-card--builtin {
  cursor: default;

  &:hover {
    border-color: rgba(var(--app-accent-rgb), 0.4);
  }
}

.builtin-tag {
  margin-left: 6px;
  border-radius: 3px;
  border: 1px solid rgba(var(--app-accent-rgb), 0.35);
  background: rgba(var(--app-accent-rgb), 0.08);
  padding: 0 4px;
  font-size: 10px;
  font-weight: 400;
  color: var(--app-accent);
  vertical-align: 1px;
}

.builtin-view {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  flex-shrink: 0;
  margin-left: auto;
  font-size: 12px;
  color: var(--app-text-tertiary);

  .tpl-card--builtin:hover & {
    color: var(--app-accent);
  }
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

.search-input {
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
</style>
