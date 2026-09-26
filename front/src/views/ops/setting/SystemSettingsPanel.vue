<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { QuestionFilled } from '@element-plus/icons-vue'
import configApi from '@/api/moudels/config'
import { normalizeLevel, useOpsConfigStore, type UsageLevel } from '../stores/config'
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

const props = defineProps<{
    form: SettingsForm
}>()

const emit = defineEmits<{
    (e: 'update:form', patch: Partial<SettingsForm>): void
}>()

const updateForm = <K extends keyof SettingsForm>(key: K, value: SettingsForm[K]) => {
    emit('update:form', { [key]: value } as Partial<SettingsForm>)
}

// ---- 使用等级 ----
// 三档递进裁剪侧边菜单/智能体工具/后台引擎（见 13-使用等级功能设计）；
// 与表单其余字段不同：等级切换经二次确认后立即保存生效，不走底部保存按钮。
const opsConfig = useOpsConfigStore()
const shortcutRecording = ref<ShortcutAction | null>(null)
const isMac = isMacPlatform()
const shortcutGroups = [
    { id: 'session', label: '会话', actions: SHORTCUT_ACTIONS.filter((action) => action.group === 'session') },
    { id: 'main', label: '主菜单', actions: SHORTCUT_ACTIONS.filter((action) => action.group === 'main') },
    { id: 'more', label: '更多菜单', actions: SHORTCUT_ACTIONS.filter((action) => action.group === 'more') },
]

function patchShortcut(action: ShortcutAction, binding: ShortcutBinding | null) {
    const next = { ...props.form.keyboardShortcuts, [action]: binding }
    const duplicate = duplicateShortcutAction(next)
    if (duplicate) {
        const duplicateLabel = SHORTCUT_ACTIONS.find((item) => item.id === duplicate)?.label ?? '其他操作'
        ElMessage.warning(`该快捷键已分配给「${duplicateLabel}」`)
        return
    }
    updateForm('keyboardShortcuts', next)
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
        ElMessage.warning('目前支持字母键和数字键')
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

function restoreDefaultShortcuts() {
    updateForm('keyboardShortcuts', defaultShortcutMap())
    shortcutRecording.value = null
}

const LEVEL_OPTIONS: { value: UsageLevel; label: string; desc: string }[] = [
    {
        value: 'basic',
        label: '初级',
        desc: '服务器管理、数据源管理（含指标采集与图表）、运维对话、图谱记忆、文件备份；不含自动化、监控告警与危险扫描。',
    },
    {
        value: 'intermediate',
        label: '中级',
        desc: '初级基础上增加：自动化任务管理、技能与工具（MCP / 技能）、审计日志；智能体具备定时任务工具。',
    },
    {
        value: 'advanced',
        label: '高级',
        desc: '全部功能：中级基础上增加监控告警、资产看板、危险扫描、运维仪表盘、趋势分析与报表中心。',
    },
]

const levelLocal = ref<UsageLevel>(props.form.usageLevel)
watch(() => props.form.usageLevel, (v) => { levelLocal.value = v })

const currentLevelDesc = computed(() =>
    LEVEL_OPTIONS.find((opt) => opt.value === levelLocal.value)?.desc ?? ''
)

const savingLevel = ref(false)

const onLevelChange = async (value: string | number | boolean | undefined) => {
    const level = normalizeLevel(String(value))
    if (level === props.form.usageLevel) return
    const target = LEVEL_OPTIONS.find((opt) => opt.value === level)
    try {
        await ElMessageBox.confirm(
            `切换为「${target?.label}」后将立即调整侧边菜单、智能体工具与后台引擎（已有数据保留不删除）。`,
            '切换使用等级',
            { confirmButtonText: '确认切换', cancelButtonText: '取消', type: 'warning' }
        )
    } catch {
        // 用户取消：回退选择
        levelLocal.value = props.form.usageLevel
        return
    }
    try {
        savingLevel.value = true
        await configApi.updateSystemConfig({ usageLevel: level })
        opsConfig.setLevel(level)
        emit('update:form', { usageLevel: level })
        ElMessage.success(`已切换为「${target?.label}」`)
    } catch (error: any) {
        levelLocal.value = props.form.usageLevel
        ElMessage.error(error?.msg || error?.message || '切换使用等级失败')
    } finally {
        savingLevel.value = false
    }
}
</script>

<template>
    <section class="section-card">
        <div class="section-title">使用等级</div>
        <el-form-item>
            <template #label>
                <span>使用等级</span>
                <el-tooltip content="三档递进控制侧边菜单、智能体工具与后台引擎的功能范围；切换经确认后立即生效，数据保留。" placement="top">
                    <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                </el-tooltip>
            </template>
            <el-radio-group
                v-model="levelLocal"
                :disabled="savingLevel"
                @update:model-value="onLevelChange"
            >
                <el-radio-button
                    v-for="opt in LEVEL_OPTIONS"
                    :key="opt.value"
                    :value="opt.value"
                >
                    {{ opt.label }}
                </el-radio-button>
            </el-radio-group>
        </el-form-item>
        <div class="level-desc">{{ currentLevelDesc }}</div>
    </section>
    <section class="section-card shortcut-settings">
        <div class="shortcut-heading">
            <div>
                <div class="section-title">快捷键</div>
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
                        @click="shortcutRecording = action.id"
                        @keydown="recordShortcut($event, action.id)"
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
        </div>
    </section>
    <section class="section-card">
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

.level-desc {
    margin-top: -8px;
    padding-left: 0;
    font-size: 12px;
    line-height: 1.6;
    color: var(--el-text-color-secondary);
}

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
