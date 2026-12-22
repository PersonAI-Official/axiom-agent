<script setup lang="ts">
import { QuestionFilled } from '@element-plus/icons-vue'
import type { SettingsForm } from './useSettingsForm'
import { usePersonAiStore } from '@/views/ops/stores/personAi'

const props = defineProps<{
    form: SettingsForm
}>()

const emit = defineEmits<{
    (e: 'update:form', patch: Partial<SettingsForm>): void
}>()

const updateForm = <K extends keyof SettingsForm>(key: K, value: SettingsForm[K]) => {
    emit('update:form', { [key]: value } as Partial<SettingsForm>)
}

const personAi = usePersonAiStore()
</script>

<template>
    <section class="section-card">
        <div class="section-title">Agent配置</div>
        <div class="section-grid">
            <el-form-item class="span-2">
                <template #label>
                    <span>System ID</span>
                    <el-tooltip content="用于鉴权，自动生成且不支持修改。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input :model-value="props.form.systemId" readonly />
            </el-form-item>
            <el-form-item class="span-2">
                <template #label>
                    <span>Base URL</span>
                    <el-tooltip content="用于 multi-agent/工具回调等需要对外访问的场景，留空则按默认行为处理。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input
                    :model-value="props.form.baseUrl"
                    placeholder="例如: http://127.0.0.1:8080/person-ai/api"
                    @update:model-value="(value) => updateForm('baseUrl', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>ReAct迭代次数上限</span>
                    <el-tooltip content="ReAct代理的最大思考-行动-观察循环次数，默认 100。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.reactMaxIterations"
                    :min="1"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('reactMaxIterations', value)"
                />
            </el-form-item>
            <el-form-item class="span-2">
                <template #label>
                    <span>公共服务地址</span>
                    <el-tooltip content="仅用于版本检查、安装包与插件客户端下载，不需要 Person-AI 登录；不会影响模型与账号连接。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input
                    :model-value="props.form.serverUrl"
                    placeholder="例如: https://personai.chat/person-ai-index"
                    @update:model-value="(value) => updateForm('serverUrl', value)"
                />
            </el-form-item>
            <el-form-item class="span-2">
                <template #label>
                    <span>工作空间路径</span>
                    <el-tooltip content="运维助手工作空间路径，启动初始化时自动填充，也可手动指定。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input
                    :model-value="props.form.workspacePath"
                    placeholder="例如: /home/user/axiom-agent/workspace"
                    @update:model-value="(value) => updateForm('workspacePath', value)"
                />
            </el-form-item>
        </div>
    </section>
    <section class="section-card">
        <div class="section-title">上下文压缩配置</div>
        <div class="section-grid">
            <el-form-item>
                <template #label>
                    <span>会话历史窗口原始记录最小值</span>
                    <el-tooltip content="保留在上下文窗口中的原始消息最小条数，默认 3。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.sessionMinOriWindowSize"
                    :min="1"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('sessionMinOriWindowSize', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>短期记忆会话个数</span>
                    <el-tooltip content="参与短期记忆组织的会话数量，默认 12。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.sessionShortSize"
                    :min="1"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('sessionShortSize', value)"
                />
            </el-form-item>
        </div>
    </section>
    <section class="section-card">
        <div class="section-title">死循环检测配置</div>
        <div class="section-grid">
            <el-form-item>
                <template #label>
                    <span>重复调用提醒次数</span>
                    <el-tooltip content="同一工具以相同参数连续调用达到该次数时提醒模型换方法；0 表示关闭提醒，默认 3。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.loopRepeatWarnAfter"
                    :min="0"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('loopRepeatWarnAfter', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>重复调用终止次数</span>
                    <el-tooltip content="相同工具+相同参数连续调用达到该次数时主动停止本轮执行；0 表示关闭重复终止，默认 5。提醒开启时必须小于终止次数。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.loopRepeatStopAfter"
                    :min="0"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('loopRepeatStopAfter', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>相同调用间隔阈值(毫秒)</span>
                    <el-tooltip content="相邻两次相同调用超过该间隔时视为新一轮重新计数，避免合法轮询被误判；0 表示不限，默认 5000。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.loopRepeatIntervalMs"
                    :min="0"
                    :step="500"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('loopRepeatIntervalMs', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>连续失败提醒次数</span>
                    <el-tooltip content="同一工具连续失败达到该次数（其间未调用其它工具）时提醒模型检查参数与前置条件；0 表示关闭提醒，默认 3。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.loopFailureWarnAfter"
                    :min="0"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('loopFailureWarnAfter', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>连续失败终止次数</span>
                    <el-tooltip content="同一工具连续失败达到该次数时主动停止本轮执行；0 表示关闭失败终止，默认 5。提醒开启时必须小于终止次数。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.loopFailureStopAfter"
                    :min="0"
                    :step="1"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('loopFailureStopAfter', value)"
                />
            </el-form-item>
            <el-form-item class="span-2">
                <template #label>
                    <span>重复检测忽略工具</span>
                    <el-tooltip content="逗号或空白分隔的工具名；这些记录类调用对重复链透明（既不计数也不重置），默认 addTodoItem,updateTodoItem,completeTodoItem。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input
                    :model-value="props.form.loopIgnoreTools"
                    placeholder="addTodoItem,updateTodoItem,completeTodoItem"
                    @update:model-value="(value) => updateForm('loopIgnoreTools', value)"
                />
            </el-form-item>
            <el-form-item class="span-2">
                <template #label>
                    <span>重复检测重置工具</span>
                    <el-tooltip content="逗号或空白分隔的工具名；这些工具成功调用后重置重复链（失败照常计数），默认 localWaitCommand,remoteGetExecOutput,askUser。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input
                    :model-value="props.form.loopRestartTools"
                    placeholder="localWaitCommand,remoteGetExecOutput,askUser"
                    @update:model-value="(value) => updateForm('loopRestartTools', value)"
                />
            </el-form-item>
        </div>
    </section>
    <section v-if="personAi.has('serverNotifications')" class="section-card">
        <div class="section-title">通知配置</div>
        <div class="section-grid">
            <el-form-item class="span-2">
                <template #label>
                    <span>通知显示</span>
                    <el-tooltip content="启动时是否弹窗展示服务端通知（固定通知 / 全部通知 / 指定通知），默认显示。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-radio-group
                    :model-value="props.form.notifyDisplayEnabled ? 'true' : 'false'"
                    @update:model-value="(value) => updateForm('notifyDisplayEnabled', value === 'true')"
                >
                    <el-radio value="true">显示</el-radio>
                    <el-radio value="false">隐藏</el-radio>
                </el-radio-group>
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
