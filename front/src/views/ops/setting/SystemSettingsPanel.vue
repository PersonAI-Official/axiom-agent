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
                    <span>服务端地址</span>
                    <el-tooltip content="授权服务根地址或 /api/v1，用于客户端鉴权与回调。" placement="top">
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
            <el-form-item>
                <template #label>
                    <span>会话最大 Token 数</span>
                    <el-tooltip content="会话上下文允许的最大 Token 数，超过后将直接截取，默认 10000。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.sessionMaxWindowToken"
                    :min="1"
                    :step="100"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('sessionMaxWindowToken', value)"
                />
            </el-form-item>
            <el-form-item>
                <template #label>
                    <span>ReAct 循环最大 Token 数</span>
                    <el-tooltip content="ReAct 循环过程中当前会话允许的最大 Token 数，超过后将截断较早的工具结果，默认 10000。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input-number
                    :model-value="props.form.reactMaxLoopToken"
                    :min="1"
                    :step="100"
                    style="width: 100%"
                    @update:model-value="(value) => updateForm('reactMaxLoopToken', value)"
                />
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
