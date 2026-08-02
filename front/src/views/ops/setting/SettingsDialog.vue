<script setup lang="ts">
import { ref, onUnmounted, toRef } from 'vue'
import SkinSettingsPanel from './SkinSettingsPanel.vue'
import AboutPanel from './AboutPanel.vue'
import ModelSettingsPanel from './ModelSettingsPanel.vue'
import SystemSettingsPanel from './SystemSettingsPanel.vue'
import OpsSettingsPanel from './OpsSettingsPanel.vue'
import NotifySettingsPanel from './NotifySettingsPanel.vue'
import SoulSettingsPanel from './SoulSettingsPanel.vue'
import { useSettingsForm } from './useSettingsForm'

const props = defineProps<{
    modelValue: boolean
}>()

const emit = defineEmits<{
    (e: 'update:modelValue', value: boolean): void
    (e: 'saved'): void
    (e: 'logout'): void
}>()

const {
    settingsForm,
    activeTab,
    chatModels,
    selectedChatModelKey,
    embeddingVendors,
    saving,
    hasSettingsFooter,
    saveSettings,
    applySettingsFormPatch,
} = useSettingsForm({
    modelValue: toRef(props, 'modelValue'),
    onClose: () => emit('update:modelValue', false),
    onSaved: () => emit('saved'),
})

const isScrolling = ref(false)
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

const updateVisible = (value: boolean) => {
    if (saving.value) {
        return
    }
    emit('update:modelValue', value)
}

const close = () => {
    if (saving.value) {
        return
    }
    emit('update:modelValue', false)
}
</script>

<template>
    <el-dialog
        :model-value="modelValue"
        @update:model-value="updateVisible"
        width="920px"
        class="settings-dialog"
        :append-to-body="true"
        :close-on-click-modal="!saving"
        :close-on-press-escape="!saving"
        :show-close="!saving"
        top="10vh"
    >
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
                    :class="{ active: activeTab === 'ops' }"
                    @click="activeTab = 'ops'"
                >
                    运维配置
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
                    :class="{ active: activeTab === 'soul' }"
                    @click="activeTab = 'soul'"
                >
                    灵魂内容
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
                    :class="{ active: activeTab === 'skin' }"
                    @click="activeTab = 'skin'"
                >
                    皮肤
                </div>
                <div
                    class="sidebar-item"
                    :class="{ active: activeTab === 'about' }"
                    @click="activeTab = 'about'"
                >
                    关于
                </div>
            </aside>
            <main class="settings-content" :class="{ 'is-scrolling': isScrolling }" @scroll="handleScroll" @wheel.stop>
                <el-form :model="settingsForm" label-position="top" class="settings-form">
                    <div v-show="activeTab === 'model'">
                        <ModelSettingsPanel
                            :form="settingsForm"
                            :chat-models="chatModels"
                            :selected-chat-model-key="selectedChatModelKey"
                            :embedding-vendors="embeddingVendors"
                            @update:form="applySettingsFormPatch"
                            @update:selected-chat-model-key="selectedChatModelKey = $event"
                        />
                    </div>

                    <div v-show="activeTab === 'system'">
                        <SystemSettingsPanel
                            :form="settingsForm"
                            @update:form="applySettingsFormPatch"
                        />
                    </div>

                    <div v-show="activeTab === 'ops'">
                        <OpsSettingsPanel
                            :form="settingsForm"
                            @update:form="applySettingsFormPatch"
                        />
                    </div>

                    <div v-show="activeTab === 'notify'">
                        <NotifySettingsPanel />
                    </div>

                    <div v-show="activeTab === 'soul'">
                        <SoulSettingsPanel
                            :form="settingsForm"
                            @update:form="applySettingsFormPatch"
                        />
                    </div>

                    <div v-show="activeTab === 'skin'">
                        <SkinSettingsPanel />
                    </div>

                    <div v-show="activeTab === 'about'">
                        <AboutPanel @logout="emit('logout')" />
                    </div>
                </el-form>
            </main>
        </div>
        <template #footer>
            <div class="dialog-footer">
                <template v-if="hasSettingsFooter">
                    <span v-if="saving" class="save-hint">正在保存配置，等待客户端初始化...</span>
                    <el-button :disabled="saving" @click="close">取消</el-button>
                    <el-button type="primary" :loading="saving" :disabled="saving" @click="saveSettings">保存</el-button>
                </template>
                <template v-else>
                    <el-button @click="close">关闭</el-button>
                </template>
            </div>
        </template>
    </el-dialog>
</template>

<style lang="scss">
.settings-dialog {
    border-radius: var(--app-radius-card);
    overflow: hidden;

    .el-dialog__header {
        display: none;
    }

    .el-dialog__body {
        padding: 0 !important;
        overflow: hidden;
    }

    .el-dialog__footer {
        flex-shrink: 0;
        border-top: 1px solid var(--app-line);
        padding: 16px 20px;
    }

    .settings-layout {
        display: flex;
        height: 560px;
    }

    .settings-sidebar {
        width: 160px;
        flex-shrink: 0;
        padding: 20px 0;
        border-right: 1px solid var(--app-line);
        background: var(--app-bg-subtle);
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

    .dialog-footer {
        display: flex;
        align-items: center;
        justify-content: flex-end;
        gap: 12px;
        height: 40px;
    }

    .save-hint {
        font-size: 12px;
        color: rgba(var(--app-text-rgb), 0.52);
    }

    .settings-form {
        display: grid;
        gap: 16px;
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
        width: calc(100vw - 20px) !important;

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

        .dialog-footer {
            flex-direction: column;
            align-items: stretch;
            height: auto;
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
