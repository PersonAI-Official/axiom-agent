<script setup lang="ts">
import { ref } from 'vue'
import { ElMessage } from 'element-plus'
import ChannelDisplayPanel from './ChannelDisplayPanel.vue'
import WeixinChannelPanel from './WeixinChannelPanel.vue'

type ChannelForm = {
    wecomEnabled: boolean
    wecomBotId: string
    wecomSecret: string
    weixinEnabled: boolean
    feishuEnabled: boolean
    feishuAppId: string
    feishuAppSecret: string
    feishuVerificationToken: string
    feishuEncryptKey: string
    feishuReceiveIdType: string
    feishuReceiveId: string
}

const props = defineProps<{
    form: ChannelForm
    wecomSecretConfigured: boolean
    feishuAppSecretConfigured: boolean
    feishuVerificationTokenConfigured: boolean
    feishuEncryptKeyConfigured: boolean
}>()

const emit = defineEmits<{
    (e: 'update:form', patch: Partial<ChannelForm>): void
}>()

const updateForm = <K extends keyof ChannelForm>(key: K, value: ChannelForm[K]) => {
    emit('update:form', { [key]: value } as Partial<ChannelForm>)
}

const weixinPanelRef = ref<any>(null)
// 通用「消息展示」小节（对所有渠道生效，task-85）：与微信面板并列的独立小节
const displayPanelRef = ref<any>(null)

const load = async () => {
    await weixinPanelRef.value?.load?.()
    try {
        await displayPanelRef.value?.load?.()
    } catch (error: any) {
        ElMessage.error(error?.msg || error?.message || '加载渠道消息展示配置失败')
    }
}

const stopPolling = () => {
    weixinPanelRef.value?.stopPolling?.()
}

const validate = () => {
    return weixinPanelRef.value?.validate?.()
}

const getWeixinPayload = () => {
    return weixinPanelRef.value?.getPayload?.()
}

/** 通用「消息展示」保存载荷（task-85）：同样并入页面既有保存流程，无独立保存按钮 */
const getChannelDisplayPayload = () => {
    return displayPanelRef.value?.getPayload?.()
}

defineExpose({
    load,
    stopPolling,
    validate,
    getWeixinPayload,
    getChannelDisplayPayload
})
</script>

<template>
    <!-- 通用「消息展示」小节（task-85）：位于通道配置页**顶部**、各渠道分组**之外**，
         与「企业微信 / 微信 / 飞书」并列同级 —— 该配置对**所有渠道**生效，
         故不得放进任何具体渠道分组内部。 -->
    <section class="section-card">
        <div class="section-title">消息展示（对所有渠道生效）</div>
        <ChannelDisplayPanel ref="displayPanelRef" />
    </section>

    <section class="section-card">
        <div class="section-title">企业微信</div>
        <div class="section-grid">
            <el-form-item label="启用企业微信" class="span-2 compact-switch">
                <el-switch
                    :model-value="form.wecomEnabled"
                    @update:model-value="(value) => updateForm('wecomEnabled', value)"
                />
                <span class="hint inline-hint">开启后连接企业微信 Bot，关闭后立即断开。</span>
            </el-form-item>
            <el-form-item v-if="form.wecomEnabled" label="Bot ID">
                <el-input
                    :model-value="form.wecomBotId"
                    placeholder="请输入企业微信 Bot ID"
                    @update:model-value="(value) => updateForm('wecomBotId', value)"
                />
            </el-form-item>
            <el-form-item v-if="form.wecomEnabled" label="Secret">
                <el-input
                    :model-value="form.wecomSecret"
                    type="password"
                    show-password
                    :placeholder="props.wecomSecretConfigured ? '留空则不修改原有 Secret' : '请输入企业微信 Secret'"
                    @update:model-value="(value) => updateForm('wecomSecret', value)"
                />
                <div v-if="props.wecomSecretConfigured" class="hint">当前 Secret 已配置，留空则沿用。</div>
            </el-form-item>
        </div>
    </section>

    <section class="section-card">
        <div class="section-title">微信</div>
        <WeixinChannelPanel
            ref="weixinPanelRef"
            :model-value="form.weixinEnabled"
            @update:model-value="(value) => updateForm('weixinEnabled', value)"
        />
    </section>

    <section class="section-card">
        <div class="section-title">飞书</div>
        <div class="section-grid">
            <el-form-item label="启用飞书" class="span-2 compact-switch">
                <el-switch
                    :model-value="form.feishuEnabled"
                    @update:model-value="(value) => updateForm('feishuEnabled', value)"
                />
                <span class="hint inline-hint">开启后通过 Socket Mode 长连接接收消息并自动回复。</span>
            </el-form-item>
            <el-form-item v-if="form.feishuEnabled" label="App ID">
                <el-input
                    :model-value="form.feishuAppId"
                    placeholder="例如: cli_xxx"
                    @update:model-value="(value) => updateForm('feishuAppId', value)"
                />
            </el-form-item>
            <el-form-item v-if="form.feishuEnabled" label="App Secret">
                <el-input
                    :model-value="form.feishuAppSecret"
                    type="password"
                    show-password
                    :placeholder="props.feishuAppSecretConfigured ? '留空则不修改原有 App Secret' : '请输入 App Secret'"
                    @update:model-value="(value) => updateForm('feishuAppSecret', value)"
                />
                <div v-if="props.feishuAppSecretConfigured" class="hint">当前 App Secret 已配置，留空则沿用。</div>
            </el-form-item>
            <el-form-item v-if="form.feishuEnabled" label="Verification Token">
                <el-input
                    :model-value="form.feishuVerificationToken"
                    type="password"
                    show-password
                    :placeholder="props.feishuVerificationTokenConfigured ? '留空则不修改原有 Token' : '请输入 Verification Token'"
                    @update:model-value="(value) => updateForm('feishuVerificationToken', value)"
                />
                <div v-if="props.feishuVerificationTokenConfigured" class="hint">当前 Token 已配置，留空则沿用。</div>
            </el-form-item>
            <el-form-item v-if="form.feishuEnabled" label="Encrypt Key">
                <el-input
                    :model-value="form.feishuEncryptKey"
                    type="password"
                    show-password
                    :placeholder="props.feishuEncryptKeyConfigured ? '留空则不修改原有 Key' : '请输入 Encrypt Key'"
                    @update:model-value="(value) => updateForm('feishuEncryptKey', value)"
                />
                <div v-if="props.feishuEncryptKeyConfigured" class="hint">当前 Key 已配置，留空则沿用。</div>
            </el-form-item>
            <el-form-item v-if="form.feishuEnabled" label="默认接收方类型">
                <el-select
                    :model-value="form.feishuReceiveIdType"
                    style="width: 100%"
                    popper-class="settings-select-popper"
                    @update:model-value="(value) => updateForm('feishuReceiveIdType', value)"
                >
                    <el-option label="chat_id" value="chat_id" />
                    <el-option label="open_id" value="open_id" />
                    <el-option label="user_id" value="user_id" />
                    <el-option label="union_id" value="union_id" />
                    <el-option label="email" value="email" />
                </el-select>
            </el-form-item>
            <el-form-item v-if="form.feishuEnabled" label="默认接收方 ID">
                <el-input
                    :model-value="form.feishuReceiveId"
                    placeholder="用于主动发送消息(可选)"
                    @update:model-value="(value) => updateForm('feishuReceiveId', value)"
                />
            </el-form-item>
        </div>
    </section>
</template>
