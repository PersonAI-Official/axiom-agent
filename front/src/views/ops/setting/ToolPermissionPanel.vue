<script setup lang="ts">
import { ref, watch } from 'vue'
import { ElMessage, ElLoading } from 'element-plus'
import { ArrowDown, ArrowRight } from '@element-plus/icons-vue'
import apiList from '@/api/apiList'

const props = defineProps<{
    visible: boolean
    active: boolean
}>()

const $api = apiList as any

interface ToolItem {
    name: string
    description: string
}

interface ToolCategory {
    categoryId: string
    categoryName: string
    description: string
    tools: ToolItem[]
}

const categories = ref<ToolCategory[]>([])
const permissions = ref<Record<string, any>>({})
const expandedCategories = ref<Record<string, boolean>>({})
const loading = ref(false)
const saving = ref(false)
const loaded = ref(false)

const PERMISSION_OPTIONS = [
    { value: 'run', label: '直接执行', color: '#34c759' },
    { value: 'ask', label: '每次询问', color: '#ff9500' },
    { value: 'no', label: '无权限', color: '#ff3b30' }
]

const CONFIRM_LEVEL_OPTIONS = [
    { value: 'critical', label: '非常危险', desc: '风险等级 ≥ 非常危险 才询问：仅不可逆破坏性操作（rm -rf 关键路径、关机等）' },
    { value: 'high', label: '高', desc: '风险等级 ≥ 高 才询问：删除/清理数据、重启停止服务、修改系统配置等重要变更' },
    { value: 'medium', label: '中', desc: '风险等级 ≥ 中 才询问：写应用文件、重载配置、安装/更新包等有限变更' },
    { value: 'low', label: '低', desc: '风险等级 ≥ 低 才询问：创建普通文件、启动服务、写日志等可回滚轻微变更' },
    { value: 'safe', label: '无风险', desc: '所有命令都询问：包括纯只读操作（查询、诊断、状态采集）' },
]

/** 选「每次询问」时可配置确认风险等级的内部确认工具（均走 LLM 五级风险判定 + ops 确认流） */
const CONFIRM_LEVEL_TOOLS = [
    'remoteRunCommand', 'localRunCommand', 'execSql',
    'remoteWriteFile', 'remoteCreateFile', 'remoteEditFileByReplace',
    'remoteDeleteFile', 'remoteRegexReplaceFile', 'remoteUploadFile', 'remoteRestoreBackup',
    'localCreateFile', 'localSetFileContent', 'localEditFileByReplace', 'localRegexReplace',
    'localDeleteFile', 'localDeleteDirectory', 'localMoveFile'
]

const hasConfirmLevelConfig = (toolName: string) => CONFIRM_LEVEL_TOOLS.includes(toolName)

const getPermission = (toolName: string): string => {
    const value = permissions.value[toolName]
    if (value && typeof value === 'object' && value.permission) {
        return value.permission
    }
    // 兼容旧词表：allow→run，deny→no
    if (value === 'allow') return 'run'
    if (value === 'deny') return 'no'
    // 后端对 MCP 管理工具默认 Ask，界面必须展示相同的实际默认值。
    if (!value && ['addMcpServer', 'updateMcpServer', 'deleteMcpServer'].includes(toolName)) return 'ask'
    return value || 'run'
}

const getConfirmLevel = (toolName: string): string => {
    const value = permissions.value[toolName]
    if (value && typeof value === 'object' && value.confirmLevel) {
        return value.confirmLevel
    }
    return 'low'
}

const setPermission = (toolName: string, value: string) => {
    if (hasConfirmLevelConfig(toolName) && value === 'ask') {
        // 内部确认工具切换为「每次询问」时，保留已有确认等级或默认 low
        const existingLevel = getConfirmLevel(toolName)
        permissions.value[toolName] = { permission: 'ask', confirmLevel: existingLevel }
    } else {
        permissions.value[toolName] = value
    }
}

const setConfirmLevel = (toolName: string, level: string) => {
    const current = permissions.value[toolName]
    if (current && typeof current === 'object') {
        permissions.value[toolName] = { ...current, confirmLevel: level }
    }
}

const toggleCategory = (categoryId: string) => {
    expandedCategories.value[categoryId] = !expandedCategories.value[categoryId]
}

const isExpanded = (categoryId: string) => !!expandedCategories.value[categoryId]

const expandAll = () => {
    categories.value.forEach(category => {
        expandedCategories.value[category.categoryId] = true
    })
}

const collapseAll = () => {
    expandedCategories.value = {}
}

const getErrorMessage = (error: any, fallback: string) => {
    return error?.msg || error?.message || fallback
}

const loadData = async (force = false) => {
    if (loading.value) {
        return
    }
    if (!force && loaded.value) {
        return
    }
    loading.value = true
    try {
        const [cats, perms] = await Promise.all([
            $api.config.getToolCategories({}),
            $api.config.getToolPermissions({})
        ])
        categories.value = Array.isArray(cats) ? cats : []
        permissions.value = (perms && typeof perms === 'object') ? perms : {}
        // 默认展开第一个分类
        if (categories.value.length > 0) {
            expandedCategories.value[categories.value[0].categoryId] = true
        }
        loaded.value = true
    } catch (error: any) {
        categories.value = []
        permissions.value = {}
        ElMessage.error(getErrorMessage(error, '加载工具权限配置失败'))
    } finally {
        loading.value = false
    }
}

const save = async () => {
    if (saving.value) {
        return
    }
    saving.value = true
    const loadingInstance = ElLoading.service({
        lock: true,
        text: '正在保存...',
        background: 'rgba(244, 246, 249, 0.78)'
    })
    try {
        await $api.config.updateToolPermissions({ permissions: permissions.value })
        ElMessage.success('工具权限配置已保存')
        loaded.value = true
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '保存失败'))
    } finally {
        loadingInstance.close()
        saving.value = false
    }
}

watch(() => [props.visible, props.active], ([visible, active]) => {
    if (visible && active) {
        loadData()
    } else if (!visible) {
        loaded.value = false
    }
}, { immediate: true })
</script>

<template>
    <div class="tool-permission-panel">
        <div class="panel-header">
            <div>
                <div class="section-title">工具权限</div>
                <div class="hint">配置每个工具的执行权限。直接执行表示无需确认即可调用（自动执行）；每次询问表示调用前需人工确认（脚本执行工具可再选确认等级，命令风险等级大于等于所选等级时才询问，低于该等级则自动执行）；无权限表示禁止调用。</div>
            </div>
            <div class="panel-actions">
                <el-button :disabled="loading || saving || !categories.length" @click="expandAll">全部展开</el-button>
                <el-button :disabled="loading || saving || !categories.length" @click="collapseAll">全部收起</el-button>
                <el-button :loading="loading" :disabled="saving" @click="loadData(true)">刷新</el-button>
                <el-button type="primary" :loading="saving" :disabled="saving || loading" @click="save">保存权限配置</el-button>
            </div>
        </div>

        <div v-loading="loading" class="tree-card">
            <el-empty v-if="!loading && !categories.length" description="暂无工具分类" />

            <div v-else class="category-list">
                <div v-for="category in categories" :key="category.categoryId" class="category-item">
                    <div
                        class="category-header"
                        :class="{ expanded: isExpanded(category.categoryId) }"
                        @click="toggleCategory(category.categoryId)"
                    >
                        <el-icon class="toggle-icon">
                            <ArrowDown v-if="isExpanded(category.categoryId)" />
                            <ArrowRight v-else />
                        </el-icon>
                        <div class="category-info">
                            <div class="category-name">{{ category.categoryName }}</div>
                            <div class="category-desc">{{ category.description || `共 ${category.tools?.length || 0} 个工具` }}</div>
                        </div>
                        <div class="category-count">{{ category.tools?.length || 0 }}</div>
                    </div>

                    <transition name="collapse">
                        <div v-show="isExpanded(category.categoryId)" class="tool-list">
                            <div
                                v-for="tool in category.tools"
                                :key="tool.name"
                                class="tool-row"
                            >
                                <div class="tool-info">
                                    <div class="tool-name">{{ tool.name }}</div>
                                    <div class="tool-desc">{{ tool.description || '-' }}</div>
                                </div>
                                <div class="permission-selector">
                                    <button
                                        v-for="option in PERMISSION_OPTIONS"
                                        :key="option.value"
                                        type="button"
                                        class="permission-btn"
                                        :class="{
                                            active: getPermission(tool.name) === option.value,
                                            [`perm-${option.value}`]: true
                                        }"
                                        :disabled="saving"
                                        @click="setPermission(tool.name, option.value)"
                                    >
                                        {{ option.label }}
                                    </button>
                                    <el-select
                                        v-if="hasConfirmLevelConfig(tool.name) && getPermission(tool.name) === 'ask'"
                                        :model-value="getConfirmLevel(tool.name)"
                                        :disabled="saving"
                                        size="small"
                                        class="confirm-level-select"
                                        popper-class="confirm-level-popper"
                                        @update:model-value="(val: string) => setConfirmLevel(tool.name, val)"
                                    >
                                        <el-option
                                            v-for="opt in CONFIRM_LEVEL_OPTIONS"
                                            :key="opt.value"
                                            :label="opt.label"
                                            :value="opt.value"
                                        >
                                            <div class="confirm-level-option">
                                                <span class="confirm-level-label">{{ opt.label }}</span>
                                                <span class="confirm-level-desc">{{ opt.desc }}</span>
                                            </div>
                                        </el-option>
                                    </el-select>
                                </div>
                            </div>
                            <el-empty
                                v-if="!category.tools || category.tools.length === 0"
                                description="该分类下暂无工具"
                                :image-size="60"
                            />
                        </div>
                    </transition>
                </div>
            </div>
        </div>
    </div>
</template>

<style scoped lang="scss">
.tool-permission-panel {
    min-width: 0;

    .panel-header {
        display: flex;
        align-items: flex-start;
        justify-content: space-between;
        gap: 16px;
        padding: 4px 24px 16px;
        margin: 0 -24px;
        position: sticky;
        top: -20px;
        z-index: 10;
        background: var(--app-bg-muted);
        border-bottom: 1px solid var(--app-line);

        @media (max-width: 720px) {
            flex-direction: column;
            top: -16px;
            margin: 0 -16px;
            padding-left: 16px;
            padding-right: 16px;
        }
    }

    .panel-actions {
        display: flex;
        align-items: center;
        gap: 10px;
        flex-shrink: 0;
        flex-wrap: wrap;
    }

    .section-title {
        color: var(--app-text);
        font-size: 16px;
        font-weight: 700;
        margin: 0 0 6px;
    }

    .hint {
        font-size: 12px;
        line-height: 1.5;
        color: var(--app-text-tertiary);
        max-width: 560px;
    }

    .tree-card {
        border-radius: var(--app-radius-card);
        border: 1px solid var(--app-line);
        background: var(--app-white);
        min-height: 200px;
        overflow: hidden;
    }

    .category-list {
        padding: 8px;
    }

    .category-item {
        border-radius: var(--app-radius-sm);
        overflow: hidden;
        margin-bottom: 6px;
        background: var(--app-bg-subtle);

        &:last-child {
            margin-bottom: 0;
        }
    }

    .category-header {
        display: flex;
        align-items: center;
        gap: 10px;
        padding: 12px 14px;
        cursor: pointer;
        user-select: none;
        transition: background 0.18s ease;

        &:hover {
            background: rgba(var(--app-text-rgb), 0.03);
        }

        &.expanded {
            border-bottom: 1px solid var(--app-line);
        }
    }

    .toggle-icon {
        font-size: 14px;
        color: var(--app-text-secondary);
        flex-shrink: 0;
        transition: transform 0.2s ease;
    }

    .category-info {
        flex: 1;
        min-width: 0;
    }

    .category-name {
        font-size: 14px;
        font-weight: 600;
        color: var(--app-text);
        line-height: 1.4;
    }

    .category-desc {
        font-size: 12px;
        color: var(--app-text-tertiary);
        margin-top: 2px;
        line-height: 1.4;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
    }

    .category-count {
        flex-shrink: 0;
        min-width: 24px;
        height: 24px;
        padding: 0 8px;
        border-radius: var(--app-radius-xs);
        background: rgba(var(--app-text-rgb), 0.08);
        color: rgba(var(--app-text-rgb), 0.72);
        font-size: 12px;
        font-weight: 600;
        display: flex;
        align-items: center;
        justify-content: center;
    }

    .tool-list {
        background: var(--app-white);
    }

    .tool-row {
        display: flex;
        align-items: center;
        gap: 14px;
        padding: 10px 14px 10px 38px;
        border-bottom: 1px solid var(--app-line);
        transition: background 0.18s ease;
        min-width: 0;
        max-width: 100%;

        &:last-child {
            border-bottom: none;
        }

        &:hover {
            background: var(--app-bg-hover);
        }
    }

    .tool-info {
        flex: 1;
        min-width: 0;
        overflow: hidden;
    }

    .tool-name {
        font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, 'Liberation Mono', monospace;
        font-size: 13px;
        font-weight: 600;
        color: var(--app-text);
        line-height: 1.4;
        overflow-wrap: break-word;
        word-break: break-all;
    }

    .tool-desc {
        font-size: 12px;
        color: var(--app-text-tertiary);
        margin-top: 2px;
        line-height: 1.4;
        overflow-wrap: break-word;
        word-break: break-word;
    }

    .permission-selector {
        display: flex;
        gap: 4px;
        flex-shrink: 0;
        align-items: center;
    }

    .confirm-level-select {
        width: 120px;
        margin-left: 4px;
    }

    .permission-btn {
        min-width: 64px;
        height: 30px;
        padding: 0 10px;
        border-radius: var(--app-radius-sm);
        border: 1px solid var(--app-line);
        background: var(--app-white);
        color: var(--app-text-secondary);
        font-size: 12px;
        font-weight: 600;
        cursor: pointer;
        transition: all 0.18s ease;
        white-space: nowrap;

        &:hover:not(:disabled) {
            background: var(--app-bg-hover);
            color: rgba(var(--app-text-rgb), 0.8);
        }

        &:disabled {
            cursor: not-allowed;
            opacity: 0.6;
        }

        &.perm-run.active {
            background: rgba(var(--app-success-rgb), 0.14);
            border-color: rgba(var(--app-success-rgb), 0.4);
            color: var(--app-success-deep);
        }

        &.perm-ask.active {
            background: rgba(var(--app-warning-rgb), 0.14);
            border-color: rgba(var(--app-warning-rgb), 0.4);
            color: var(--app-warning-text);
        }

        &.perm-no.active {
            background: rgba(var(--app-danger-rgb), 0.14);
            border-color: rgba(var(--app-danger-rgb), 0.4);
            color: var(--app-danger-deep);
        }
    }


    :deep(.el-empty) {
        padding: 36px 0;
    }

    @media (max-width: 720px) {
        .tool-row {
            flex-direction: column;
            align-items: stretch;
            gap: 8px;
            padding-left: 14px;
        }

        .permission-selector {
            justify-content: flex-start;
        }

        .permission-btn {
            flex: 1;
        }
    }
}

.collapse-enter-active,
.collapse-leave-active {
    transition: opacity 0.2s ease;
}

.collapse-enter-from,
.collapse-leave-to {
    opacity: 0;
}
</style>

<!-- 下拉框挂载到 body，scoped 样式无法生效，此处用非 scoped 样式配合 popper-class -->
<style lang="scss">
.confirm-level-popper {
    .el-select-dropdown__item {
        height: auto;
        min-height: 34px;
        line-height: 1.4;
        padding-top: 4px;
        padding-bottom: 4px;
    }

    .confirm-level-option {
        display: flex;
        flex-direction: column;
        gap: 2px;
    }

    .confirm-level-label {
        font-size: 13px;
        font-weight: 600;
        color: var(--app-text);
    }

    .confirm-level-desc {
        font-size: 12px;
        color: var(--app-text-tertiary);
        white-space: normal;
    }
}
</style>
