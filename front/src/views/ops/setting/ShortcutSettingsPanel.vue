<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { ElMessage } from 'element-plus'
import type { SettingsForm } from './useSettingsForm'
import {
    SHORTCUT_ACTIONS,
    defaultShortcutMap,
    duplicateShortcutAction,
    formatShortcut,
    isMacPlatform,
    isSupportedCode,
    type ShortcutAction,
    type ShortcutBinding,
} from '../stores/keyboardShortcuts'

const props = defineProps<{ form: SettingsForm }>()
const emit = defineEmits<{ (e: 'update:form', patch: Partial<SettingsForm>): void }>()

const shortcutRecording = ref<ShortcutAction | null>(null)
const isMac = isMacPlatform()
const shortcutGroups = [
    { id: 'session', label: '会话', actions: SHORTCUT_ACTIONS.filter((action) => action.group === 'session') },
    { id: 'main', label: '主菜单', actions: SHORTCUT_ACTIONS.filter((action) => action.group === 'main') },
    { id: 'more', label: '更多菜单', actions: SHORTCUT_ACTIONS.filter((action) => action.group === 'more') },
]

function startRecording(event: MouseEvent, action: ShortcutAction) {
    ;(event.currentTarget as HTMLButtonElement).focus()
    shortcutRecording.value = action
}

function patchShortcut(action: ShortcutAction, binding: ShortcutBinding | null) {
    const next = { ...props.form.keyboardShortcuts, [action]: binding }
    const duplicate = duplicateShortcutAction(next)
    if (duplicate) {
        const duplicateLabel = SHORTCUT_ACTIONS.find((item) => item.id === duplicate)?.label ?? '其他操作'
        ElMessage.warning(`该快捷键已分配给「${duplicateLabel}」`)
        return
    }
    emit('update:form', { keyboardShortcuts: next })
}

function recordShortcut(event: KeyboardEvent, action: ShortcutAction) {
    if (event.code === 'Escape') {
        event.preventDefault()
        shortcutRecording.value = null
        return
    }
    if (['Meta', 'Control', 'Alt', 'Shift'].includes(event.key)) {
        event.preventDefault()
        return
    }
    event.preventDefault()
    if (!isSupportedCode(event.code)) {
        ElMessage.warning('目前支持字母键、数字键和逗号键')
        return
    }
    if (!event.metaKey && !event.ctrlKey && !event.altKey) {
        ElMessage.warning(`请同时按下 ${isMac ? '⌘、⌃ 或 ⌥' : 'Ctrl 或 Alt'} 键`)
        return
    }
    patchShortcut(action, {
        code: event.code,
        meta: event.metaKey,
        ctrl: event.ctrlKey,
        alt: event.altKey,
        shift: event.shiftKey,
    })
    shortcutRecording.value = null
}

function onRecordingKeydown(event: KeyboardEvent) {
    const action = shortcutRecording.value
    if (!action) return
    // 在捕获阶段处理，避免 WebView 未将焦点交给按钮时录制失效，
    // 也避免同一按键继续触发 OpsShell 的全局快捷键。
    event.preventDefault()
    event.stopImmediatePropagation()
    recordShortcut(event, action)
}

onMounted(() => document.addEventListener('keydown', onRecordingKeydown, true))
onUnmounted(() => document.removeEventListener('keydown', onRecordingKeydown, true))

function restoreDefaultShortcuts() {
    emit('update:form', { keyboardShortcuts: defaultShortcutMap() })
    shortcutRecording.value = null
}
</script>

<template>
    <section class="section-card shortcut-settings">
        <div class="shortcut-heading">
            <div>
                <div class="section-title">快捷键配置</div>
                <div class="shortcut-help">点击快捷键后按下组合键；macOS 使用物理按键识别，Option+字母会保留字母显示。</div>
            </div>
            <el-button size="small" @click="restoreDefaultShortcuts">恢复默认</el-button>
        </div>
        <div v-for="group in shortcutGroups" :key="group.id" class="shortcut-group">
            <div class="shortcut-group-title">{{ group.label }}</div>
            <div v-for="action in group.actions" :key="action.id" class="shortcut-row">
                <span class="shortcut-label">{{ action.label }}</span>
                <div class="shortcut-controls">
                    <button
                        class="shortcut-record"
                        :class="{ 'is-recording': shortcutRecording === action.id }"
                        :data-shortcut-recorder="shortcutRecording === action.id ? 'true' : undefined"
                        type="button"
                        @click="startRecording($event, action.id)"
                    >
                        {{ shortcutRecording === action.id ? '请按下快捷键…' : formatShortcut(props.form.keyboardShortcuts[action.id]) }}
                    </button>
                    <el-button
                        v-if="props.form.keyboardShortcuts[action.id]"
                        text
                        size="small"
                        @click="patchShortcut(action.id, null)"
                    >清除</el-button>
                </div>
            </div>
        </div>
    </section>
</template>

<style scoped>
.shortcut-heading,
.shortcut-row,
.shortcut-controls {
    display: flex;
    align-items: center;
}

.shortcut-heading {
    justify-content: space-between;
    gap: 16px;
}

.shortcut-help {
    margin-top: 5px;
    color: var(--el-text-color-secondary);
    font-size: 12px;
    line-height: 1.5;
}

.shortcut-group + .shortcut-group {
    margin-top: 18px;
}

.shortcut-group-title {
    margin: 12px 0 4px;
    color: var(--el-text-color-secondary);
    font-size: 12px;
}

.shortcut-row {
    min-height: 40px;
    justify-content: space-between;
    gap: 12px;
    border-bottom: 1px solid var(--el-border-color-lighter);
}

.shortcut-label {
    font-size: 13px;
}

.shortcut-controls {
    gap: 4px;
}

.shortcut-record {
    min-width: 112px;
    padding: 6px 10px;
    border: 1px solid var(--el-border-color);
    border-radius: 6px;
    background: var(--el-fill-color-blank);
    color: var(--el-text-color-primary);
    cursor: pointer;
}

.shortcut-record.is-recording {
    border-color: var(--el-color-primary);
    color: var(--el-color-primary);
}
</style>
