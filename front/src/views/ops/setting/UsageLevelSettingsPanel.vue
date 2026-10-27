<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { Check, Close, QuestionFilled } from '@element-plus/icons-vue'
import configApi from '@/api/moudels/config'
import { normalizeLevel, useOpsConfigStore, type UsageLevel } from '../stores/config'
import type { SettingsForm } from './useSettingsForm'

const props = defineProps<{
    form: SettingsForm
}>()

const emit = defineEmits<{
    (e: 'update:form', patch: Partial<SettingsForm>): void
}>()

// ---- 使用等级 ----
// 三档递进裁剪侧边菜单/智能体工具/后台引擎（见 13-使用等级功能设计）；
// 与表单其余字段不同：等级切换经二次确认后立即保存生效，不走底部保存按钮。
const opsConfig = useOpsConfigStore()

const LEVEL_OPTIONS: { value: UsageLevel; label: string; desc: string }[] = [
    {
        value: 'basic',
        label: '初级',
        desc: '服务器管理、数据源管理（含指标采集与图表）、运维对话、图谱记忆、文件备份；不含自动化、监控告警、中间件与应用、依赖拓扑与危险扫描。',
    },
    {
        value: 'intermediate',
        label: '中级',
        desc: '初级基础上增加：自动化任务管理、技能与工具（MCP / 技能）、审计日志；智能体具备定时任务工具。',
    },
    {
        value: 'advanced',
        label: '高级',
        desc: '全部功能：中级基础上增加监控告警、中间件与应用、依赖拓扑、可观测查询、看板管理、危险扫描、运维仪表盘、趋势分析与报表中心。',
    },
]

const levelLocal = ref<UsageLevel>(props.form.usageLevel)
watch(() => props.form.usageLevel, (v) => { levelLocal.value = v })

const currentLevelDesc = computed(() =>
    LEVEL_OPTIONS.find((opt) => opt.value === levelLocal.value)?.desc ?? ''
)

const savingLevel = ref(false)

const onLevelChange = async (value: string | number | boolean | undefined) => {
    const level = normalizeLevel(String(value))
    if (level === props.form.usageLevel) return
    const target = LEVEL_OPTIONS.find((opt) => opt.value === level)
    try {
        await ElMessageBox.confirm(
            `切换为「${target?.label}」后将立即调整侧边菜单、智能体工具与后台引擎（已有数据保留不删除）。`,
            '切换使用等级',
            { confirmButtonText: '确认切换', cancelButtonText: '取消', type: 'warning' }
        )
    } catch {
        // 用户取消：回退选择
        levelLocal.value = props.form.usageLevel
        return
    }
    try {
        savingLevel.value = true
        await configApi.updateSystemConfig({ usageLevel: level })
        opsConfig.setLevel(level)
        emit('update:form', { usageLevel: level })
        ElMessage.success(`已切换为「${target?.label}」`)
    } catch (error: any) {
        levelLocal.value = props.form.usageLevel
        ElMessage.error(error?.msg || error?.message || '切换使用等级失败')
    } finally {
        savingLevel.value = false
    }
}

// ---- 三档功能对比（13-使用等级功能设计 §13.2/§13.3/§13.5 面向用户的浓缩版）----
type LevelMatrixRow = {
    feature: string
    note?: string
    basic: boolean
    intermediate: boolean
    advanced: boolean
}

const LEVEL_MATRIX: LevelMatrixRow[] = [
    {
        feature: '基础页面',
        note: '运维对话、服务器管理、数据源管理、图谱记忆、文件备份',
        basic: true,
        intermediate: true,
        advanced: true,
    },
    {
        feature: '指标采集与图表展示',
        note: '数据源指标图表、「立即采集」，采集全等级运行',
        basic: true,
        intermediate: true,
        advanced: true,
    },
    {
        feature: '自动化任务管理',
        note: '创建、编辑、启停与查看定时任务',
        basic: false,
        intermediate: true,
        advanced: true,
    },
    {
        feature: '技能与工具',
        note: 'MCP 服务管理、技能管理',
        basic: false,
        intermediate: true,
        advanced: true,
    },
    {
        feature: '审计日志',
        note: '操作追溯',
        basic: false,
        intermediate: true,
        advanced: true,
    },
    {
        feature: '定时任务 / 技能 / MCP 智能体工具',
        note: '智能体可管理定时任务、读取技能、调用 MCP 工具',
        basic: false,
        intermediate: true,
        advanced: true,
    },
    {
        feature: '定时任务引擎',
        note: '后台定时触发智能体任务（巡检等），低等级下已有任务暂停触发',
        basic: false,
        intermediate: true,
        advanced: true,
    },
    {
        feature: '自动化流程与内置模板',
        note: '「自动化流程」tab 与采集 / 扫描类内置任务模板',
        basic: false,
        intermediate: false,
        advanced: true,
    },
    {
        feature: '监控告警',
        note: '全部告警页面 + 告警判定、自动排查、分析报告、通知推送',
        basic: false,
        intermediate: false,
        advanced: true,
    },
    {
        feature: '监控告警智能体工具',
        note: 'queryMetrics / getClusterOverview / listAlerts / reportAlert',
        basic: false,
        intermediate: false,
        advanced: true,
    },
    {
        feature: '中间件与应用资产管理',
        note: '中间件 / 业务应用查询、新增、修改、删除、连接检测与最新指标查看',
        basic: false,
        intermediate: false,
        advanced: true,
    },
    {
        feature: '依赖拓扑',
        note: '业务依赖 / 部署关系查询、影响面分析与依赖边维护（新增 / 删除）',
        basic: false,
        intermediate: false,
        advanced: true,
    },
    {
        feature: '中间件 / 拓扑智能体工具',
        note: 'searchResources / getResource / addResource / updateResource / removeResource / queryTopology / addDependency / removeDependency 等',
        basic: false,
        intermediate: false,
        advanced: true,
    },
    {
        feature: '可观测智能体工具',
        note: 'PromQL 指标查询、链路检索与标签深钻（外部指标源 / 链路源）',
        basic: false,
        intermediate: false,
        advanced: true,
    },
    {
        feature: '看板管理',
        note: '看板编辑与桌面看板（悬浮置顶窗口）',
        basic: false,
        intermediate: false,
        advanced: true,
    },
    {
        feature: '运维仪表盘 / 趋势分析 / 报表中心 / 采集日志',
        basic: false,
        intermediate: false,
        advanced: true,
    },
    {
        feature: '危险扫描',
        note: '自动扫描引擎与扫描页面',
        basic: false,
        intermediate: false,
        advanced: true,
    },
]

const LEVEL_MATRIX_COLUMNS: { key: UsageLevel; label: string }[] = [
    { key: 'basic', label: '初级' },
    { key: 'intermediate', label: '中级' },
    { key: 'advanced', label: '高级' },
]

const LEVEL_NOTES = [
    '三档严格递进：高级包含中级全部功能，中级包含初级全部功能。',
    '切换生效时机：侧边菜单即时调整；智能体工具与系统提示词在下次会话生效；后台引擎下一轮循环生效。',
    '已产生的告警、指标、报表、扫描数据与已有定时任务保留不删除；恢复等级后继续执行。',
]

const highlightCurrentLevel = ({ column }: { column: { property?: string } }) => {
    if (column?.property === levelLocal.value) {
        return { background: 'rgba(var(--app-text-rgb), 0.05)' }
    }
    return {}
}
</script>

<template>
    <section class="section-card">
        <div class="section-title">使用等级</div>
        <div class="level-tip">三档递进控制侧边菜单、智能体工具与后台引擎的功能范围；切换经确认后立即生效，数据保留。</div>
        <el-form-item>
            <template #label>
                <span>当前等级</span>
                <el-tooltip content="切换后立即调整侧边菜单、智能体工具与后台引擎；具体差异见下方功能对比表。" placement="top">
                    <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                </el-tooltip>
            </template>
            <el-radio-group
                v-model="levelLocal"
                :disabled="savingLevel"
                @update:model-value="onLevelChange"
            >
                <el-radio-button
                    v-for="opt in LEVEL_OPTIONS"
                    :key="opt.value"
                    :value="opt.value"
                >
                    {{ opt.label }}
                </el-radio-button>
            </el-radio-group>
        </el-form-item>
        <div class="level-desc">{{ currentLevelDesc }}</div>
    </section>
    <section class="section-card">
        <div class="section-title">等级功能对比</div>
        <el-table
            :data="LEVEL_MATRIX"
            class="level-table"
            :cell-style="highlightCurrentLevel"
            :header-cell-style="highlightCurrentLevel"
        >
            <el-table-column label="功能" min-width="240">
                <template #default="{ row }">
                    <div class="feature-cell">
                        <span class="feature-name">{{ row.feature }}</span>
                        <span v-if="row.note" class="feature-note">{{ row.note }}</span>
                    </div>
                </template>
            </el-table-column>
            <el-table-column
                v-for="col in LEVEL_MATRIX_COLUMNS"
                :key="col.key"
                :label="col.label"
                :prop="col.key"
                width="90"
                align="center"
            >
                <template #default="{ row }">
                    <el-icon v-if="row[col.key]" class="level-yes"><Check /></el-icon>
                    <el-icon v-else class="level-no"><Close /></el-icon>
                </template>
            </el-table-column>
        </el-table>
        <ul class="level-notes">
            <li v-for="note in LEVEL_NOTES" :key="note">{{ note }}</li>
        </ul>
    </section>
</template>

<style scoped lang="scss">
.label-tip-icon {
    margin-left: 4px;
    color: var(--el-text-color-secondary);
    cursor: help;
    vertical-align: -2px;
}

.level-tip {
    margin: -6px 0 10px;
    font-size: 12px;
    line-height: 1.6;
    color: var(--el-text-color-secondary);
}

.level-desc {
    margin-top: -8px;
    padding-left: 0;
    font-size: 12px;
    line-height: 1.6;
    color: var(--el-text-color-secondary);
}

.level-table {
    --el-table-border-color: var(--app-line);
    --el-table-header-bg-color: transparent;
    --el-table-header-text-color: var(--app-text-secondary);
    --el-table-bg-color: transparent;
    --el-table-tr-bg-color: transparent;
    --el-table-row-hover-bg-color: rgba(var(--app-text-rgb), 0.03);

    :deep(.el-table__header th.el-table__cell) {
        font-weight: 600;
    }

    :deep(.el-table__body td.el-table__cell) {
        padding: 8px 0;
    }
}

.feature-cell {
    display: flex;
    flex-direction: column;
    gap: 2px;
}

.feature-name {
    font-size: 13px;
    color: var(--app-text);
}

.feature-note {
    font-size: 12px;
    line-height: 1.5;
    color: var(--el-text-color-secondary);
}

.level-yes {
    color: var(--el-color-success);
}

.level-no {
    color: rgba(var(--app-text-rgb), 0.24);
}

.level-notes {
    margin: 12px 0 0;
    padding-left: 18px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 12px;
    line-height: 1.6;
    color: rgba(var(--app-text-rgb), 0.52);
}
</style>
