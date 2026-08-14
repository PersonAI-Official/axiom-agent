<script setup lang="ts">
import { QuestionFilled } from '@element-plus/icons-vue'
import type { SettingsForm } from './useSettingsForm'

const props = defineProps<{
    form: SettingsForm
}>()

const emit = defineEmits<{
    (e: 'update:form', patch: Partial<SettingsForm>): void
}>()

const updateForm = <K extends keyof SettingsForm>(key: K, value: SettingsForm[K]) => {
    emit('update:form', { [key]: value } as Partial<SettingsForm>)
}
</script>

<template>
    <section class="section-card">
        <div class="section-title">巡检配置</div>
        <div class="section-grid">
            <el-form-item class="span-2 compact-switch">
                <template #label>
                    <span>启用定时巡检</span>
                    <el-tooltip content="关闭后，所有定时巡检任务触发时将被跳过。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-switch
                    :model-value="props.form.opsInspectionEnabled"
                    @update:model-value="(value) => updateForm('opsInspectionEnabled', Boolean(value))"
                />
                <span class="inline-hint">关闭后定时巡检任务将不再执行</span>
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>巡检超时时间（分钟）</span>
                    <el-tooltip content="单次巡检任务的最大执行时间，超过后自动终止，默认 30 分钟。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.opsInspectionTimeoutMin"
                    :min="1"
                    :step="5"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('opsInspectionTimeoutMin', value)"
                />
            </el-form-item>
            <el-form-item class="span-2 compact-switch">
                <template #label>
                    <span>巡检异常自动告警</span>
                    <el-tooltip content="开启后，巡检发现服务/主机异常时会自动写入告警表。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-switch
                    :model-value="props.form.opsInspectionAutoAlert"
                    @update:model-value="(value) => updateForm('opsInspectionAutoAlert', Boolean(value))"
                />
                <span class="inline-hint">发现异常自动写入 ops_alert 并联动排查</span>
            </el-form-item>
        </div>
    </section>
    <section class="section-card">
        <div class="section-title">告警配置</div>
        <div class="section-grid">
            <el-form-item>
                <template #label>
                    <span>CPU 告警阈值（%）</span>
                    <el-tooltip content="CPU 单次采样达到该百分比时触发 critical 告警，默认 90%。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.opsAlertCpuThreshold"
                    :min="0"
                    :max="100"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('opsAlertCpuThreshold', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>内存告警阈值（%）</span>
                    <el-tooltip content="内存单次采样达到该百分比时触发 critical 告警，默认 85%。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.opsAlertMemoryThreshold"
                    :min="0"
                    :max="100"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('opsAlertMemoryThreshold', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>磁盘告警阈值（%）</span>
                    <el-tooltip content="磁盘根分区采样达到该百分比时触发 warning 告警，默认 85%。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.opsAlertDiskThreshold"
                    :min="0"
                    :max="100"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('opsAlertDiskThreshold', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>主机失联判定失败次数</span>
                    <el-tooltip content="连续采样失败达到该次数时判定主机失联（critical），默认 3 次。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.opsAlertOfflineFailCount"
                    :min="1"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('opsAlertOfflineFailCount', value)"
                />
            </el-form-item>
            <el-form-item class="span-2 compact-switch">
                <template #label>
                    <span>自动处理告警</span>
                    <el-tooltip content="开启后，定时报表任务在分析未处理告警的同时自动执行处理动作；关闭则仅输出分析报告。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-switch
                    :model-value="props.form.opsAlertAutoHandle"
                    @update:model-value="(value) => updateForm('opsAlertAutoHandle', Boolean(value))"
                />
                <span class="inline-hint">开启后定时报表任务自动分析并处理未处理告警；禁用则仅分析不处理</span>
            </el-form-item>
        </div>
    </section>
    <section class="section-card">
        <div class="section-title">采集与排查配置</div>
        <div class="section-grid">
            <el-form-item>
                <template #label>
                    <span>指标采集间隔（秒）</span>
                    <el-tooltip content="运维指标采集的间隔时间（秒），范围 10-3600，默认 60。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.opsCollectIntervalSec"
                    :min="10"
                    :max="3600"
                    :step="10"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('opsCollectIntervalSec', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>指标明细保留时长（小时）</span>
                    <el-tooltip content="服务器指标明细数据的保留时长（小时），超过后自动清理，默认 24。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.opsMetricRetentionHours"
                    :min="1"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('opsMetricRetentionHours', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>预测结果保留天数</span>
                    <el-tooltip content="预测结果数据的保留天数，超过后自动清理，默认 90。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.opsPredictionRetentionDays"
                    :min="1"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('opsPredictionRetentionDays', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>告警排查防抖窗口（分钟）</span>
                    <el-tooltip content="告警自动排查的防抖窗口时间（分钟），同一主机在该窗口内仅触发一次排查，默认 30。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.opsAnalyzeDebounceMin"
                    :min="1"
                    :step="5"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('opsAnalyzeDebounceMin', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>告警排查并发上限</span>
                    <el-tooltip content="告警自动排查的最大并发数，范围 1-50，默认 2。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.opsAnalyzeConcurrency"
                    :min="1"
                    :max="50"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('opsAnalyzeConcurrency', value)"
                />
            </el-form-item>
        </div>
    </section>
    <section class="section-card">
        <div class="section-title">脚本确认执行等级</div>
        <div class="section-grid">
            <el-form-item class="span-2">
                <template #label>
                    <span>确认执行等级</span>
                    <el-tooltip content="系统判断脚本风险等级后，根据此配置自动决定是否需要人工确认执行。选择&quot;无风险&quot;则所有等级都需要确认执行；选择&quot;所有等级自动执行&quot;则任何等级都不需要确认。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-select
                    :model-value="props.form.opsScriptConfirmLevel"
                    style="width: 100%"
                    @update:model-value="(value: string) => updateForm('opsScriptConfirmLevel', value)"
                >
                    <el-option label="非常危险（才需要确认执行）" value="critical" />
                    <el-option label="高（及其之上的等级需要确认执行）" value="high" />
                    <el-option label="中（及其之上的等级需要确认执行）" value="medium" />
                    <el-option label="低（及其之上的等级需要确认执行）" value="low" />
                    <el-option label="无风险（及其之上的等级需要确认执行）" value="safe" />
                    <el-option label="所有等级自动执行" value="auto" />
                </el-select>
            </el-form-item>
        </div>
    </section>
</template>

<style scoped>
.label-tip-icon {
    margin-left: 4px;
    color: var(--el-text-color-secondary);
    cursor: help;
    vertical-align: -2px;
}
</style>
