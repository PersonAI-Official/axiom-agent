<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import { ElLoading, ElMessage } from 'element-plus'
import { ArrowLeft } from 'lucide-vue-next'
import { useRoute } from 'vue-router'
import apiList from '@/api/apiList'
import SkinSettingsPanel from './SkinSettingsPanel.vue'
import AboutPanel from './AboutPanel.vue'
import ModelSettingsPanel from './ModelSettingsPanel.vue'
import SystemSettingsPanel from './SystemSettingsPanel.vue'
import ShortcutSettingsPanel from './ShortcutSettingsPanel.vue'
import UsageLevelSettingsPanel from './UsageLevelSettingsPanel.vue'
import OpsSettingsPanel from './OpsSettingsPanel.vue'
import NotifySettingsPanel from './NotifySettingsPanel.vue'
import SoulSettingsPanel from './SoulSettingsPanel.vue'
import { useSettingsForm } from './useSettingsForm'
import ChannelSettingsPanel from './ChannelSettingsPanel.vue'
import SecretKeySettingsPanel from './SecretKeySettingsPanel.vue'
import ToolPermissionPanel from './ToolPermissionPanel.vue'
import MetricSourceSettingsPanel from './MetricSourceSettingsPanel.vue'

const emit = defineEmits<{
    (e: 'close'): void
    (e: 'saved'): void
    (e: 'logout'): void
}>()

// 路由页面：挂载后即视为可见，触发配置加载
const visible = ref(false)

const {
    settingsForm,
    activeTab,
    saving,
    hasSettingsFooter,
    saveSettings,
    applySettingsFormPatch,
} = useSettingsForm({
    modelValue: visible,
    onClose: () => emit('close'),
    onSaved: () => emit('saved'),
})

// 支持 ?tab=xxx 深链打开指定页签（如用户菜单“更多皮肤”进入设置-皮肤）；
// 已在设置页时若 query 变化同样生效，无 tab 参数时回退系统配置
const route = useRoute()
const SETTINGS_TABS = ['system', 'usageLevel', 'model', 'soul', 'ops', 'notify', 'channel', 'secretKey', 'metricSource', 'toolPermission', 'skin', 'shortcuts', 'about']
watch(() => route.query.tab, (t) => {
    const tab = String(t ?? '')
    activeTab.value = SETTINGS_TABS.includes(tab) ? tab : 'system'
}, { immediate: true })

onMounted(() => {
    visible.value = true
})

const isScrolling = ref(false)

// ---- 扩展面板（渠道 / 密钥 / 工具权限），移植自原 chat 设置 ----
const $api = apiList as any

const channelForm = ref({
    wecomEnabled: false,
    wecomBotId: '',
    wecomSecret: '',
    weixinEnabled: false,
    feishuEnabled: false,
    feishuAppId: '',
    feishuAppSecret: '',
    feishuVerificationToken: '',
    feishuEncryptKey: '',
    feishuReceiveIdType: 'chat_id',
    feishuReceiveId: ''
})

const applyChannelFormPatch = (patch: Partial<typeof channelForm.value>) => {
    Object.assign(channelForm.value, patch)
}

const wecomSecretConfigured = ref(false)
const feishuAppSecretConfigured = ref(false)
const feishuVerificationTokenConfigured = ref(false)
const feishuEncryptKeyConfigured = ref(false)
const channelPanelRef = ref<any>(null)
const channelSaving = ref(false)

const pageSaving = computed(() => saving.value || channelSaving.value)
const showSettingsFooter = computed(() => hasSettingsFooter.value || activeTab.value === 'channel')

const loadWeComConfig = async () => {
    try {
        const res = await $api.config.getWeComConfig()
        channelForm.value.wecomEnabled = Boolean(res?.enabled)
        channelForm.value.wecomBotId = String(res?.botId || '')
        channelForm.value.wecomSecret = ''
        wecomSecretConfigured.value = Boolean(res?.secretConfigured)
    } catch (error) {
        channelForm.value.wecomEnabled = false
        channelForm.value.wecomBotId = ''
        channelForm.value.wecomSecret = ''
        wecomSecretConfigured.value = false
    }
}

const loadFeishuConfig = async () => {
    try {
        const res = await $api.config.getFeishuConfig()
        channelForm.value.feishuEnabled = Boolean(res?.enabled)
        channelForm.value.feishuAppId = String(res?.appId || '')
        channelForm.value.feishuAppSecret = ''
        feishuAppSecretConfigured.value = Boolean(res?.appSecretConfigured)
        channelForm.value.feishuVerificationToken = ''
        feishuVerificationTokenConfigured.value = Boolean(res?.verificationTokenConfigured)
        channelForm.value.feishuEncryptKey = ''
        feishuEncryptKeyConfigured.value = Boolean(res?.encryptKeyConfigured)
        channelForm.value.feishuReceiveIdType = String(res?.receiveIdType || 'chat_id')
        channelForm.value.feishuReceiveId = String(res?.receiveId || '')
    } catch (error) {
        channelForm.value.feishuEnabled = false
        channelForm.value.feishuAppId = ''
        channelForm.value.feishuAppSecret = ''
        feishuAppSecretConfigured.value = false
        channelForm.value.feishuVerificationToken = ''
        feishuVerificationTokenConfigured.value = false
        channelForm.value.feishuEncryptKey = ''
        feishuEncryptKeyConfigured.value = false
        channelForm.value.feishuReceiveIdType = 'chat_id'
        channelForm.value.feishuReceiveId = ''
    }
}

const saveChannelSettings = async () => {
    if (channelSaving.value) {
        return
    }
    let loading: ReturnType<typeof ElLoading.service> | null = null
    try {
        if (channelForm.value.wecomEnabled && !channelForm.value.wecomBotId.trim()) {
            ElMessage.warning('启用企业微信时请输入 Bot ID')
            return
        }
        if (channelForm.value.wecomEnabled && !channelForm.value.wecomSecret.trim() && !wecomSecretConfigured.value) {
            ElMessage.warning('启用企业微信时请输入 Secret')
            return
        }
        if (channelForm.value.feishuEnabled && !channelForm.value.feishuAppId.trim()) {
            ElMessage.warning('启用飞书时请输入 App ID')
            return
        }
        if (channelForm.value.feishuEnabled && !channelForm.value.feishuAppSecret.trim() && !feishuAppSecretConfigured.value) {
            ElMessage.warning('启用飞书时请输入 App Secret')
            return
        }
        if (channelForm.value.feishuEnabled && !channelForm.value.feishuVerificationToken.trim() && !feishuVerificationTokenConfigured.value) {
            ElMessage.warning('启用飞书时请输入 Verification Token')
            return
        }
        if (channelForm.value.feishuEnabled && !channelForm.value.feishuEncryptKey.trim() && !feishuEncryptKeyConfigured.value) {
            ElMessage.warning('启用飞书时请输入 Encrypt Key')
            return
        }
        const weixinValidationMessage = channelPanelRef.value?.validate?.()
        if (weixinValidationMessage) {
            ElMessage.warning(weixinValidationMessage)
            return
        }
        channelSaving.value = true
        loading = ElLoading.service({
            lock: true,
            text: '正在保存配置并等待客户端初始化...',
            background: 'rgba(244, 246, 249, 0.78)'
        })

        await $api.config.updateWeComConfig({
            enabled: channelForm.value.wecomEnabled,
            botId: channelForm.value.wecomBotId,
            secret: channelForm.value.wecomSecret
        })

        await $api.config.updateFeishuConfig({
            enabled: channelForm.value.feishuEnabled,
            appId: channelForm.value.feishuAppId,
            appSecret: channelForm.value.feishuAppSecret,
            verificationToken: channelForm.value.feishuVerificationToken,
            encryptKey: channelForm.value.feishuEncryptKey,
            receiveIdType: channelForm.value.feishuReceiveIdType,
            receiveId: channelForm.value.feishuReceiveId
        })

        await $api.config.updateWeixinConfig(channelPanelRef.value?.getWeixinPayload?.() || {
            enabled: false
        })

        ElMessage.success('配置已保存')
        emit('close')
        emit('saved')
    } catch (error: any) {
        ElMessage.error(error?.msg || error?.message || '保存配置失败')
    } finally {
        loading?.close()
        channelSaving.value = false
    }
}

const handleSave = async () => {
    if (activeTab.value === 'channel') {
        await saveChannelSettings()
        return
    }
    await saveSettings()
}

watch(visible, async (newVal) => {
    if (newVal) {
        await Promise.allSettled([loadWeComConfig(), loadFeishuConfig()])
        if (activeTab.value === 'channel') {
            await channelPanelRef.value?.load?.()
        }
    } else {
        channelPanelRef.value?.stopPolling?.()
    }
})

watch(activeTab, async (nextTab, prevTab) => {
    if (prevTab === 'channel') {
        channelPanelRef.value?.stopPolling?.()
    }
    if (visible.value && nextTab === 'channel') {
        await channelPanelRef.value?.load?.()
    }
})
let scrollHideTimer: number | null = null

const handleScroll = () => {
    isScrolling.value = true
    if (scrollHideTimer !== null) {
        window.clearTimeout(scrollHideTimer)
    }
    scrollHideTimer = window.setTimeout(() => {
        isScrolling.value = false
    }, 1500)
}

onUnmounted(() => {
    if (scrollHideTimer !== null) {
        window.clearTimeout(scrollHideTimer)
    }
})

const close = () => {
    if (pageSaving.value) {
        return
    }
    emit('close')
}
</script>

<template>
    <div class="settings-page">
        <header class="settings-header">
            <button class="back-btn" :disabled="pageSaving" @click="close">
                <ArrowLeft :size="15" :stroke-width="1.75" />
                <span>返回</span>
            </button>
            <span class="settings-title">系统配置</span>
        </header>
        <div class="settings-layout">
            <aside class="settings-sidebar">
                <div
                    class="sidebar-item"
                    :class="{ active: activeTab === 'system' }"
                    @click="activeTab = 'system'"
                >
                    系统配置
                </div>
                <div
                    class="sidebar-item"
                    :class="{ active: activeTab === 'usageLevel' }"
                    @click="activeTab = 'usageLevel'"
                >
                    使用等级
                </div>
                <div
                    class="sidebar-item"
                    :class="{ active: activeTab === 'model' }"
                    @click="activeTab = 'model'"
                >
                    模型配置
                </div>
                <div
                    class="sidebar-item"
                    :class="{ active: activeTab === 'soul' }"
                    @click="activeTab = 'soul'"
                >
                    灵魂内容
                </div>
                <div
                    class="sidebar-item"
                    :class="{ active: activeTab === 'ops' }"
                    @click="activeTab = 'ops'"
                >
                    运维配置
                </div>
                <div
                    class="sidebar-item"
                    :class="{ active: activeTab === 'metricSource' }"
                    @click="activeTab = 'metricSource'"
                >
                    外部指标源
                </div>
                <div
                    class="sidebar-item"
                    :class="{ active: activeTab === 'notify' }"
                    @click="activeTab = 'notify'"
                >
                    通知设置
                </div>
                <div
                    class="sidebar-item"
                    :class="{ active: activeTab === 'channel' }"
                    @click="activeTab = 'channel'"
                >
                    通道配置
                </div>
                <div
                    class="sidebar-item"
                    :class="{ active: activeTab === 'secretKey' }"
                    @click="activeTab = 'secretKey'"
                >
                    密钥配置
                </div>
                <div
                    class="sidebar-item"
                    :class="{ active: activeTab === 'toolPermission' }"
                    @click="activeTab = 'toolPermission'"
                >
                    工具权限
                </div>
                <div
                    class="sidebar-item"
                    :class="{ active: activeTab === 'skin' }"
                    @click="activeTab = 'skin'"
                >
                    皮肤
                </div>
                <div
                    class="sidebar-item"
                    :class="{ active: activeTab === 'shortcuts' }"
                    @click="activeTab = 'shortcuts'"
                >
                    快捷键配置
                </div>
                <div
                    class="sidebar-item"
                    :class="{ active: activeTab === 'about' }"
                    @click="activeTab = 'about'"
                >
                    关于
                </div>
            </aside>
            <main class="settings-content" :class="{ 'is-scrolling': isScrolling }" @scroll="handleScroll">
                <el-form :model="settingsForm" label-position="top" class="settings-form">
                    <div v-show="activeTab === 'system'">
                        <SystemSettingsPanel
                            :form="settingsForm"
                            @update:form="applySettingsFormPatch"
                        />
                    </div>

                    <div v-show="activeTab === 'usageLevel'">
                        <UsageLevelSettingsPanel
                            :form="settingsForm"
                            @update:form="applySettingsFormPatch"
                        />
                    </div>

                    <div v-show="activeTab === 'model'">
                        <ModelSettingsPanel
                            :form="settingsForm"
                            @update:form="applySettingsFormPatch"
                        />
                    </div>

                    <div v-show="activeTab === 'soul'">
                        <SoulSettingsPanel
                            :form="settingsForm"
                            @update:form="applySettingsFormPatch"
                        />
                    </div>

                    <div v-show="activeTab === 'ops'">
                        <OpsSettingsPanel
                            :form="settingsForm"
                            :visible="visible"
                            :active="activeTab === 'ops'"
                            @update:form="applySettingsFormPatch"
                        />
                    </div>

                    <div v-show="activeTab === 'notify'">
                        <NotifySettingsPanel />
                    </div>

                    <div v-show="activeTab === 'channel'">
                        <ChannelSettingsPanel
                            ref="channelPanelRef"
                            :form="channelForm"
                            :wecom-secret-configured="wecomSecretConfigured"
                            :feishu-app-secret-configured="feishuAppSecretConfigured"
                            :feishu-verification-token-configured="feishuVerificationTokenConfigured"
                            :feishu-encrypt-key-configured="feishuEncryptKeyConfigured"
                            @update:form="applyChannelFormPatch"
                        />
                    </div>

                    <div v-show="activeTab === 'metricSource'">
                        <MetricSourceSettingsPanel :form="settingsForm" :visible="visible" />
                    </div>

                    <div v-show="activeTab === 'secretKey'">
                        <SecretKeySettingsPanel
                            :visible="visible"
                            :active="activeTab === 'secretKey'"
                        />
                    </div>

                    <div v-show="activeTab === 'toolPermission'">
                        <ToolPermissionPanel
                            :visible="visible"
                            :active="activeTab === 'toolPermission'"
                        />
                    </div>

                    <div v-show="activeTab === 'skin'">
                        <SkinSettingsPanel />
                    </div>

                    <div v-show="activeTab === 'shortcuts'">
                        <ShortcutSettingsPanel
                            :form="settingsForm"
                            @update:form="applySettingsFormPatch"
                        />
                    </div>

                    <div v-show="activeTab === 'about'">
                        <AboutPanel @logout="emit('logout')" />
                    </div>
                </el-form>
            </main>
        </div>
        <footer class="settings-footer">
            <template v-if="showSettingsFooter">
                <span v-if="pageSaving" class="save-hint">正在保存配置，等待客户端初始化...</span>
                <el-button :disabled="pageSaving" @click="close">取消</el-button>
                <el-button type="primary" :loading="pageSaving" :disabled="pageSaving" @click="handleSave">保存</el-button>
            </template>
            <template v-else>
                <el-button @click="close">返回</el-button>
            </template>
        </footer>
    </div>
</template>

<style lang="scss">
.settings-page {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    height: 100%;
    overflow: hidden;
    background: var(--app-white);

    .settings-header {
        display: flex;
        flex-shrink: 0;
        align-items: center;
        gap: 12px;
        height: 48px;
        border-bottom: 1px solid var(--app-line);
        padding: 0 20px;
    }

    .back-btn {
        display: flex;
        align-items: center;
        gap: 6px;
        border: none;
        border-radius: var(--app-radius-xs);
        background: transparent;
        padding: 6px 10px;
        font-size: 13px;
        color: var(--app-text-secondary);
        cursor: pointer;
        transition: background 0.2s, color 0.2s;

        &:hover {
            background: var(--app-bg-hover);
            color: var(--app-text);
        }
    }

    .settings-title {
        font-size: 14px;
        font-weight: 600;
        color: var(--app-text);
    }

    .settings-layout {
        display: flex;
        flex: 1;
        min-height: 0;
    }

    .settings-sidebar {
        width: 160px;
        flex-shrink: 0;
        padding: 20px 0;
        border-right: 1px solid var(--app-line);
        background: var(--app-bg-subtle);
        overflow-y: auto;
    }

    .sidebar-item {
        padding: 10px 20px;
        font-size: 14px;
        font-weight: 600;
        color: var(--app-text-secondary);
        cursor: pointer;
        transition: all 0.18s ease;
        border-left: 3px solid transparent;

        &:hover {
            color: var(--app-text);
            background: rgba(var(--app-text-rgb), 0.04);
        }

        &.active {
            color: var(--app-text);
            background: rgba(var(--app-text-rgb), 0.06);
            border-left-color: var(--app-text);
        }
    }

    .settings-content {
        flex: 1;
        min-width: 0;
        min-height: 0;
        padding: 20px 24px;
        overflow-y: auto;
        overflow-x: hidden;
        overscroll-behavior: contain;
        -webkit-overflow-scrolling: touch;

        &::-webkit-scrollbar {
            width: 6px;
        }

        &::-webkit-scrollbar-track {
            background: rgba(var(--app-text-rgb), 0.04);
            border-radius: 3px;
        }

        &::-webkit-scrollbar-thumb {
            background: transparent;
            border-radius: 3px;
            transition: background 0.3s ease;
        }

        &.is-scrolling::-webkit-scrollbar-thumb {
            background: rgba(var(--app-text-rgb), 0.14);
        }

        &::-webkit-scrollbar-thumb:hover {
            background: rgba(var(--app-text-rgb), 0.22);
        }
    }

    .section-title {
        color: var(--app-text);
        font-size: 16px;
        font-weight: 700;
        margin: 0 0 14px;
    }

    .el-form-item__label {
        color: rgba(var(--app-text-rgb), 0.72);
        font-weight: 600;
        padding-bottom: 4px;
    }

    .hint {
        margin-top: 6px;
        font-size: 12px;
        color: rgba(var(--app-text-rgb), 0.48);
    }

    .el-input__wrapper {
        min-height: 34px;
        background: rgba(var(--app-text-rgb), 0.04) !important;
        box-shadow: 0 0 0 1px var(--app-line) inset !important;
        border-radius: var(--app-radius-sm);
        transition: background 0.2s ease, box-shadow 0.2s ease;

        &:hover {
            background: rgba(var(--app-text-rgb), 0.06) !important;
            box-shadow: 0 0 0 1px var(--app-line-dark) inset !important;
        }

        &.is-focus {
            background: var(--app-white) !important;
            box-shadow: 0 0 0 1px rgba(var(--app-text-rgb), 0.4) inset !important;
        }
    }

    .el-select__wrapper {
        min-height: 34px;
        background: rgba(var(--app-text-rgb), 0.04) !important;
        box-shadow: 0 0 0 1px var(--app-line) inset !important;
        border-radius: var(--app-radius-sm);
        transition: background 0.2s ease, box-shadow 0.2s ease;

        &:hover {
            background: rgba(var(--app-text-rgb), 0.06) !important;
            box-shadow: 0 0 0 1px var(--app-line-dark) inset !important;
        }

        &.is-focused {
            background: var(--app-white) !important;
            box-shadow: 0 0 0 1px rgba(var(--app-text-rgb), 0.4) inset !important;
        }
    }

    .el-input__inner {
        color: var(--app-text) !important;
        &::placeholder {
            color: rgba(var(--app-text-rgb), 0.36) !important;
        }
    }

    .el-button {
        min-height: 34px;
        padding: 0 14px;
        border-radius: var(--app-radius-sm) !important;
        font-size: 13px;
        font-weight: 500;
    }

    .el-switch {
        --el-switch-on-color: var(--app-primary);
        --el-switch-off-color: rgba(var(--app-text-rgb), 0.16);
    }

    .settings-footer {
        display: flex;
        flex-shrink: 0;
        align-items: center;
        justify-content: flex-end;
        gap: 12px;
        border-top: 1px solid var(--app-line);
        padding: 16px 20px;
    }

    .save-hint {
        font-size: 12px;
        color: rgba(var(--app-text-rgb), 0.52);
    }

    .settings-form {
        display: grid;
        gap: 16px;

        > * {
            min-width: 0;
        }
    }

    .section-card {
        padding: 2px 0 0;
        background: transparent;
        border: none;
        box-shadow: none;
    }

    .section-card + .section-card {
        margin-top: 4px;
        padding-top: 18px;
        border-top: 1px solid var(--app-line);
    }

    .section-grid {
        display: grid;
        grid-template-columns: repeat(2, minmax(0, 1fr));
        gap: 4px 14px;
    }

    .span-2 {
        grid-column: 1 / -1;
    }

    .compact-switch .el-form-item__content {
        display: flex;
        align-items: center;
        gap: 10px;
        min-height: 34px;
    }

    .inline-hint {
        margin-top: 0;
        font-size: 12px;
        color: rgba(var(--app-text-rgb), 0.48);
    }

    .el-form-item {
        margin-bottom: 12px;
    }

    @media (max-width: 720px) {
        .settings-layout {
            flex-direction: column;
        }

        .settings-sidebar {
            width: 100%;
            flex-direction: row;
            display: flex;
            padding: 12px 0;
            border-right: none;
            border-bottom: 1px solid var(--app-line);
        }

        .sidebar-item {
            border-left: none;
            border-bottom: 3px solid transparent;
            padding: 8px 16px;

            &.active {
                border-bottom-color: var(--app-text);
                border-left-color: transparent;
            }
        }

        .settings-content {
            padding: 16px;
        }

        .section-grid {
            grid-template-columns: 1fr;
        }

        .span-2 {
            grid-column: auto;
        }

        .settings-footer {
            flex-direction: column;
            align-items: stretch;
        }
    }
}

/* Dropdown scrollbar styles for settings page */
.settings-select-popper {
    .el-select-dropdown__wrap {
        /* Standard */
        scrollbar-width: thin;
        scrollbar-color: transparent transparent;
        transition: scrollbar-color 0.3s;

        &:hover {
            scrollbar-color: rgba(var(--app-gray-10-rgb), 0.3) transparent;
        }

        /* Webkit */
        &::-webkit-scrollbar {
            width: 6px;
        }

        &::-webkit-scrollbar-thumb {
            background: transparent;
            border-radius: 3px;
            transition: background 0.3s ease;
        }

        &:hover::-webkit-scrollbar-thumb {
            background: rgba(var(--app-text-rgb), 0.14);
        }

        &::-webkit-scrollbar-thumb:hover {
            background: rgba(var(--app-text-rgb), 0.22);
        }
    }
}
</style>
