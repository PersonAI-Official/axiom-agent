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
        <div class="section-title">灵魂内容配置</div>
        <div class="section-grid">
            <el-form-item class="span-2">
                <template #label>
                    <span>运维助手提示词（Soul）</span>
                    <el-tooltip content="运维助手的场景提示词，保存后立即生效；留空则使用内置默认提示词。" placement="top">
                        <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </template>
                <el-input
                    :model-value="props.form.soulContent"
                    type="textarea"
                    :autosize="{ minRows: 14, maxRows: 30 }"
                    resize="vertical"
                    placeholder="请输入运维助手的场景提示词..."
                    @update:model-value="(value) => updateForm('soulContent', value)"
                />
                <div class="hint">修改后保存即写入 system_config.soulContent，下一条对话立即生效。</div>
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
