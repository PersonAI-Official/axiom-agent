<script setup lang="ts">
import { computed } from 'vue'
import type { ChatModelOption, EmbeddingVendor, SettingsForm } from './useSettingsForm'

const props = defineProps<{
    form: SettingsForm
    chatModels: ChatModelOption[]
    selectedChatModelKey: string
    embeddingVendors: EmbeddingVendor[]
}>()

const emit = defineEmits<{
    (e: 'update:form', patch: Partial<SettingsForm>): void
    (e: 'update:selectedChatModelKey', value: string): void
}>()

const updateForm = <K extends keyof SettingsForm>(key: K, value: SettingsForm[K]) => {
    emit('update:form', { [key]: value } as Partial<SettingsForm>)
}

const updateSelectedChatModelKey = (value: string) => {
    emit('update:selectedChatModelKey', value)
}

const chatModelKey = (opt: ChatModelOption) => `${opt.vendor}:${opt.code}`

const isOpenAiVendor = computed(() => props.form.modelVendor === 'openai')
const isServerRemoteVendor = computed(() => props.form.modelVendor === 'server_remote')
const needsModelConfig = computed(() => !isServerRemoteVendor.value)
const isOpenAiEmbeddingVendor = computed(() => props.form.embeddingVendor === 'openai')
const isServerRemoteEmbeddingVendor = computed(() => props.form.embeddingVendor === 'server_remote')
const needsEmbeddingConfig = computed(() => !isServerRemoteEmbeddingVendor.value)
</script>

<template>
    <section class="section-card">
        <div class="section-title">对话模型</div>
        <div class="section-grid">
            <el-form-item label="对话模型" class="span-2">
                <el-select
                    :model-value="props.selectedChatModelKey"
                    placeholder="请选择对话模型"
                    filterable
                    style="width: 100%"
                    popper-class="settings-select-popper"
                    @update:model-value="updateSelectedChatModelKey"
                >
                    <el-option
                        v-for="opt in props.chatModels"
                        :key="chatModelKey(opt)"
                        :label="opt.label || `${opt.vendor}:${opt.code}`"
                        :value="chatModelKey(opt)"
                    />
                </el-select>
                <div v-if="isServerRemoteVendor" class="hint">远程服务模式，无需配置模型地址和密钥。</div>
            </el-form-item>
            <el-form-item v-if="isOpenAiVendor" label="模型 API 地址">
                <el-input
                    :model-value="props.form.modelUrl"
                    placeholder="例如: https://api.openai.com/v1"
                    @update:model-value="(value) => updateForm('modelUrl', value)"
                />
            </el-form-item>
            <el-form-item v-if="needsModelConfig" label="模型名称">
                <el-input
                    :model-value="props.form.modelName"
                    placeholder="例如: gpt-4-turbo"
                    @update:model-value="(value) => updateForm('modelName', value)"
                />
            </el-form-item>
            <el-form-item v-if="needsModelConfig" label="API Key" class="span-2">
                <el-input
                    :model-value="props.form.apiKey"
                    type="password"
                    show-password
                    placeholder="留空则不修改原有 Key"
                    @update:model-value="(value) => updateForm('apiKey', value)"
                />
            </el-form-item>
            <el-form-item v-if="needsModelConfig" label="多模态大模型" class="span-2">
                <el-switch
                    :model-value="props.form.modelMultimodal"
                    @update:model-value="(value) => updateForm('modelMultimodal', Boolean(value))"
                />
                <div class="hint">开启后该模型可使用图片理解能力</div>
            </el-form-item>
        </div>
    </section>

    <section class="section-card">
        <div class="section-title">嵌入模型</div>
        <div class="section-grid">
            <el-form-item label="嵌入模型" class="span-2">
                <el-select
                    :model-value="props.form.embeddingVendor"
                    placeholder="请选择嵌入模型"
                    style="width: 100%"
                    popper-class="settings-select-popper"
                    @update:model-value="(value) => updateForm('embeddingVendor', value)"
                >
                    <el-option
                        v-for="opt in props.embeddingVendors"
                        :key="opt.code"
                        :label="opt.desc ? `${opt.desc} (${opt.code})` : opt.code"
                        :value="opt.code"
                    />
                </el-select>
                <div v-if="isServerRemoteEmbeddingVendor" class="hint">远程服务模式，无需配置嵌入模型地址和密钥。</div>
            </el-form-item>
            <el-form-item v-if="isOpenAiEmbeddingVendor" label="嵌入模型 API 地址">
                <el-input
                    :model-value="props.form.embeddingUrl"
                    placeholder="例如: https://api.openai.com/v1"
                    @update:model-value="(value) => updateForm('embeddingUrl', value)"
                />
            </el-form-item>
            <el-form-item v-if="needsEmbeddingConfig" label="嵌入模型名称">
                <el-input
                    :model-value="props.form.embeddingModelName"
                    placeholder="例如: text-embedding-3-small"
                    @update:model-value="(value) => updateForm('embeddingModelName', value)"
                />
            </el-form-item>
            <el-form-item v-if="needsEmbeddingConfig" label="嵌入模型 API Key" class="span-2">
                <el-input
                    :model-value="props.form.embeddingApiKey"
                    type="password"
                    show-password
                    placeholder="留空则不修改原有 Key"
                    @update:model-value="(value) => updateForm('embeddingApiKey', value)"
                />
            </el-form-item>
        </div>
    </section>
</template>
