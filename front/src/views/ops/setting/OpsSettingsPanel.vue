<script setup lang="ts">
import { QuestionFilled } from '@element-plus/icons-vue'
import type { SettingsForm } from './useSettingsForm'
import {
    DEFAULT_OPS_VIRUS_PROC_FP,
    DEFAULT_OPS_VIRUS_LKM_FP,
    DEFAULT_OPS_VIRUS_FILE_PATTERN,
} from './useSettingsForm'

const props = defineProps<{
    form: SettingsForm
    visible: boolean
    active: boolean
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
                    <span>连接数占比告警阈值（%）</span>
                    <el-tooltip content="实际 TCP 连接数占服务器配置的最大连接数（ulimit -n）比例达到该百分比时触发 warning 告警；最大连接数不可用时不判定，默认 85%。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.opsAlertConnThreshold"
                    :min="0"
                    :max="100"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('opsAlertConnThreshold', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>带宽占比告警阈值（%）</span>
                    <el-tooltip content="网络下载/上传速率占服务器最大带宽（up 状态物理网卡速率之和）比例达到该百分比时触发 warning 告警；最大带宽不可用时不判定，默认 85%。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.opsAlertBandwidthThreshold"
                    :min="0"
                    :max="100"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('opsAlertBandwidthThreshold', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>速率突增告警百分比（%）</span>
                    <el-tooltip content="网络下载/上传、磁盘读/写速率相对近期基线（最近 10 次采样均值，样本不足 3 次不判定）上涨超过该百分比时触发 warning 告警，默认 300%。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.opsAlertSpikePercent"
                    :min="10"
                    :max="10000"
                    :step="50"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('opsAlertSpikePercent', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>网络速率突增下限（KB/s）</span>
                    <el-tooltip content="网络速率低于该值时不参与突增判定，避免低流量下的百分比误报，默认 1024 KB/s。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.opsAlertNetSpikeFloorKbps"
                    :min="0"
                    :step="256"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('opsAlertNetSpikeFloorKbps', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>磁盘 IO 速率突增下限（KB/s）</span>
                    <el-tooltip content="磁盘读/写速率低于该值时不参与突增判定，避免低负载下的百分比误报，默认 5120 KB/s。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.opsAlertDiskSpikeFloorKbps"
                    :min="0"
                    :step="1024"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('opsAlertDiskSpikeFloorKbps', value)"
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
                    <span>开启服务器告警分析 LLM 自动修复</span>
                    <el-tooltip content="开启后，服务器告警分析处理智能体在分析未处理告警的同时，按下方说明的场景范围自动执行修复动作；关闭则仅分析原因并输出报告。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-switch
                    :model-value="props.form.opsAlertAutoHandle"
                    @update:model-value="(value) => updateForm('opsAlertAutoHandle', Boolean(value))"
                />
                <span class="inline-hint">开启后自动分析并修复未处理告警；关闭则仅分析不处理</span>
            </el-form-item>
            <el-form-item class="span-2">
                <template #label>
                    <span>允许服务器告警分析处理 LLM 自动修复说明</span>
                    <el-tooltip content="该说明会注入服务器告警分析处理智能体的提示词，限定允许自动修复的场景范围；范围外的问题仅分析原因并给出建议。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input
                    type="textarea"
                    :rows="7"
                    :model-value="props.form.opsAlertAutoFixScope"
                    :disabled="!props.form.opsAlertAutoHandle"
                    @update:model-value="(value: string) => updateForm('opsAlertAutoFixScope', value)"
                />
                <div class="hint">仅在「开启服务器告警分析 LLM 自动修复」时生效</div>
            </el-form-item>
            <el-form-item class="span-2 compact-switch">
                <template #label>
                    <span>开启数据库自动修复</span>
                    <el-tooltip content="开启后，数据源告警分析处理智能体在分析未处理告警的同时，按下方说明的场景范围自动执行修复动作（如 killSession、低危清理 SQL）；关闭则仅分析原因并给出建议，默认关闭。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-switch
                    :model-value="props.form.opsDbAutoHandle"
                    @update:model-value="(value) => updateForm('opsDbAutoHandle', Boolean(value))"
                />
                <span class="inline-hint">开启后自动分析并修复数据源告警；关闭则仅分析不处理</span>
            </el-form-item>
            <el-form-item class="span-2">
                <template #label>
                    <span>允许数据库告警分析处理 LLM 自动修复说明</span>
                    <el-tooltip content="该说明会注入数据源告警分析处理智能体的提示词，限定允许自动修复的场景范围；范围外的问题仅分析原因并给出建议，以此控制数据库修复范围。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input
                    type="textarea"
                    :rows="5"
                    :model-value="props.form.opsDbAutoFixScope"
                    :disabled="!props.form.opsDbAutoHandle"
                    @update:model-value="(value: string) => updateForm('opsDbAutoFixScope', value)"
                />
                <div class="hint">仅在「开启数据库自动修复」时生效；留空保存后恢复内置默认场景</div>
            </el-form-item>
            <el-form-item class="span-2 compact-switch">
                <template #label>
                    <span>开启 SQL 控制台只读模式</span>
                    <el-tooltip content="开启后，在 SQL 控制台手动执行的非 SELECT 语句一律需要人工确认；仅作用于 SQL 控制台手动执行，不影响 LLM 工具的确认判定（由工具权限与确认等级控制），默认开启。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-switch
                    :model-value="props.form.opsDbReadOnlyEnabled"
                    @update:model-value="(value) => updateForm('opsDbReadOnlyEnabled', Boolean(value))"
                />
                <span class="inline-hint">开启后控制台手写 SQL 的写操作需人工确认；关闭则按确认等级阈值判定</span>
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
                    <el-tooltip content="告警自动排查的防抖窗口时间（分钟），同一主机在同一告警类型（如 CPU、内存、磁盘）的窗口内仅触发一次排查，默认 30。" placement="top">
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
        <div class="section-title">病毒特征库（危险扫描）</div>
        <div class="section-grid">
            <el-form-item class="span-2">
                <template #label>
                    <span>恶意进程名指纹</span>
                    <el-tooltip
                        content="危险扫描「命中已知恶意程序进程指纹」规则使用的名单，grep -E 正则语法，用 | 分隔多个特征；作用于进程名与启动参数。"
                        placement="top"
                    >
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input
                    type="textarea"
                    :rows="3"
                    :model-value="props.form.opsVirusProcFp"
                    :placeholder="DEFAULT_OPS_VIRUS_PROC_FP"
                    @update:model-value="(value: string) => updateForm('opsVirusProcFp', value)"
                />
                <div class="hint">留空保存后恢复内置默认名单</div>
            </el-form-item>
            <el-form-item class="span-2">
                <template #label>
                    <span>恶意内核模块指纹</span>
                    <el-tooltip
                        content="危险扫描「命中已知恶意内核模块指纹」规则使用的名单，grep -E 正则语法，用 | 分隔多个特征；作用于已加载内核模块（lsmod）名称。"
                        placement="top"
                    >
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input
                    type="textarea"
                    :rows="3"
                    :model-value="props.form.opsVirusLkmFp"
                    :placeholder="DEFAULT_OPS_VIRUS_LKM_FP"
                    @update:model-value="(value: string) => updateForm('opsVirusLkmFp', value)"
                />
                <div class="hint">留空保存后恢复内置默认名单</div>
            </el-form-item>
            <el-form-item class="span-2">
                <template #label>
                    <span>恶意文件命名特征</span>
                    <el-tooltip
                        content="危险扫描「用户可写目录近 14 天新增可疑可执行文件」重规则（默认禁用）使用的名单，grep -E 正则语法，用 | 分隔多个特征；作用于文件全路径。"
                        placement="top"
                    >
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input
                    type="textarea"
                    :rows="3"
                    :model-value="props.form.opsVirusFilePattern"
                    :placeholder="DEFAULT_OPS_VIRUS_FILE_PATTERN"
                    @update:model-value="(value: string) => updateForm('opsVirusFilePattern', value)"
                />
                <div class="hint">留空保存后恢复内置默认名单；修改对下一次扫描生效</div>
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
