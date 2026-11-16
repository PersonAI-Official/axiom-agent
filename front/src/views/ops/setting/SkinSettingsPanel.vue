<script setup lang="ts">
import { onMounted, ref, watch } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { open } from '@tauri-apps/plugin-dialog'
import skinApi, { SkinExistsError } from '@/api/moudels/skin'
import type { SkinInfo, SkinJson } from '@/api/moudels/skin'
import { useSkinStore } from '@/config/pinia/skin'
import { usePersonAiStore } from '@/views/ops/stores/personAi'
import SkinMarketPanel from './SkinMarketPanel.vue'
import SkinEditorDialog from './SkinEditorDialog.vue'
import { MagicStick, Upload, ShoppingBag, Check } from '@element-plus/icons-vue'

const skinStore = useSkinStore()
const personAi = usePersonAiStore()

const view = ref<'installed' | 'market'>('installed')
watch(
    () => personAi.enabled,
    (enabled) => {
        if (!enabled) view.value = 'installed'
    },
)
const applyingId = ref('')
const placeholderColors = ref<Record<string, string>>({})
const editorVisible = ref(false)
const editorSkinId = ref('')

const httpUrlPattern = /^https?:\/\//i
const hasRemotePreview = (skin: SkinInfo) => !!skin.previewUrl && httpUrlPattern.test(skin.previewUrl)

const loadPreviews = async () => {
    // 每次全量重建占位色，避免编辑保存或外部变更后沿用旧色
    placeholderColors.value = {}
    for (const skin of skinStore.installedSkins) {
        if (skin.error) continue
        if (hasRemotePreview(skin)) continue
        if (skin.hasPreview) {
            if (!skinStore.previewUrlCache[skin.id]) {
                try {
                    await skinStore.getPreviewUrl(skin.id)
                } catch {
                    // 预览图读取失败时保留占位色块
                }
            }
        } else if (!placeholderColors.value[skin.id]) {
            try {
                const data = await skinApi.get(skin.id)
                const colors = data?.skinJson?.colors || {}
                placeholderColors.value[skin.id] = colors['--el-color-primary'] || Object.values(colors)[0] || '#c0c4cc'
            } catch {
                placeholderColors.value[skin.id] = '#c0c4cc'
            }
        }
    }
}

const refresh = async () => {
    // installedSkins 变更会触发下方 watch 统一重载预览，包括 skin-changed 事件带来的外部变更
    await skinStore.loadInstalledSkins()
}

watch(() => skinStore.installedSkins, () => {
    loadPreviews()
})

const handleApply = async (id: string) => {
    if (applyingId.value) return
    applyingId.value = id
    try {
        // 后端 activate 后会 emit skin-changed，由 store 的事件监听统一应用皮肤并刷新列表
        await skinStore.activate(id)
        ElMessage.success('皮肤已应用')
    } catch {
        // invokeCommand 已弹出错误提示
    } finally {
        applyingId.value = ''
    }
}

const handleExport = async (id: string) => {
    try {
        const exported = await skinStore.exportSkin(id)
        if (exported) ElMessage.success('皮肤已导出')
    } catch {
        // invokeCommand 已弹出错误提示
    }
}

const handleUninstall = async (id: string, name: string) => {
    try {
        await ElMessageBox.confirm(`确认卸载皮肤「${name}」吗？`, '提示', {
            confirmButtonText: '卸载',
            cancelButtonText: '取消',
            type: 'warning'
        })
    } catch {
        return
    }
    try {
        await skinStore.uninstall(id)
        ElMessage.success('皮肤已卸载')
    } catch {
        // invokeCommand 已弹出错误提示
    }
}

const handleImport = async () => {
    try {
        const selected = await open({
            multiple: false,
            filters: [{ name: '皮肤包', extensions: ['zip'] }]
        })
        if (!selected || typeof selected !== 'string') return
        const info = await importWithOverwriteConfirm(selected)
        if (info) ElMessage.success(`皮肤「${info.name}」已安装`)
    } catch {
        // invokeCommand 已弹出错误提示
    }
}

const importWithOverwriteConfirm = async (zipPath: string) => {
    try {
        return await skinStore.installFromPath(zipPath)
    } catch (e) {
        if (!(e instanceof SkinExistsError)) throw e
        try {
            await ElMessageBox.confirm(`${e.message}，是否覆盖安装？`, '提示', {
                confirmButtonText: '覆盖',
                cancelButtonText: '取消',
                type: 'warning'
            })
        } catch {
            return null
        }
        return await skinStore.installFromPath(zipPath, true)
    }
}

const handleEdit = (id: string) => {
    editorSkinId.value = id
    editorVisible.value = true
}

const DEFAULT_COLORS: Record<string, string> = {
    '--el-color-primary': '#2b2b2f',
    '--el-color-primary-rgb': '43, 43, 47',
    '--el-color-primary-light-3': '#4a4a50',
    '--el-color-primary-light-5': '#6a6a71',
    '--el-color-primary-light-7': '#96969c',
    '--el-color-primary-light-8': '#b8b8bd',
    '--el-color-primary-light-9': '#d7d7db',
    '--el-color-primary-dark-2': '#232327',
    '--el-bg-color': '#f8f8fa',
    '--el-bg-color-page': '#e7e7eb',
    '--el-bg-color-overlay': 'rgba(241, 241, 244, 0.98)',
    '--el-fill-color-blank': 'rgba(248, 248, 250, 0.98)',
    '--el-fill-color-light': 'rgba(242, 242, 246, 0.98)',
    '--el-fill-color-lighter': 'rgba(246, 246, 248, 0.98)',
    '--el-fill-color-dark': 'rgba(29, 29, 31, 0.08)',
    '--el-text-color-primary': '#1d1d1f',
    '--el-text-color-regular': 'rgba(29, 29, 31, 0.78)',
    '--el-text-color-secondary': 'rgba(29, 29, 31, 0.56)',
    '--el-text-color-placeholder': 'rgba(29, 29, 31, 0.36)',
    '--el-border-color': 'rgba(29, 29, 31, 0.08)',
    '--el-border-color-light': 'rgba(29, 29, 31, 0.06)',
    '--el-border-color-lighter': 'rgba(29, 29, 31, 0.04)',
    '--el-border-radius-base': '14px',
    '--el-border-radius-round': '999px',
    '--el-mask-color': 'rgba(34, 34, 38, 0.18)',
    '--app-font-family': '\'Noto Sans CJK SC\', \'Microsoft YaHei UI\', \'Microsoft YaHei\', \'PingFang SC\', \'Helvetica Neue\', Arial',
    '--app-code-font-family': '\'Cascadia Code\', \'Cascadia Mono\', \'JetBrains Mono\', \'Fira Code\', Consolas, \'SFMono-Regular\', Menlo, Monaco, monospace',
    '--app-font-size-xs': '12px',
    '--app-font-size-sm': '13px',
    '--app-font-size-content': '13px',
    '--app-font-size-base': '14px',
    '--app-font-size-md': '15px',
    '--app-font-size-lg': '16px',
    '--app-font-size-stat': '24px',
    '--app-font-size-title': '26px',
    '--app-font-size-main': 'clamp(18px, 2.4vw, 26px)',
    '--app-font-weight-bold': '700'
}

const handleCreateBlank = async () => {
    let name = ''
    try {
        const result = await ElMessageBox.prompt('请输入新皮肤名称', '新建空白皮肤', {
            confirmButtonText: '创建',
            cancelButtonText: '取消',
            inputPlaceholder: '例如：我的深色主题',
            inputValidator: (value) => (value && value.trim() ? true : '请输入皮肤名称')
        })
        name = result.value.trim()
    } catch {
        return
    }
    const skinJson: SkinJson = {
        id: '',
        name,
        version: '1.0.0',
        colors: { ...DEFAULT_COLORS }
    }
    try {
        const info = await skinApi.create({ name, skinJson: JSON.stringify(skinJson) })
        ElMessage.success(`皮肤「${info.name}」已创建`)
        await refresh()
        handleEdit(info.id)
    } catch {
        // invokeCommand 已弹出错误提示
    }
}

const handleCreateFromCurrent = async () => {
    const activeId = skinStore.activeSkinId
    if (!activeId) {
        ElMessage.warning('当前没有激活的皮肤')
        return
    }
    let name = ''
    try {
        const result = await ElMessageBox.prompt('请输入新皮肤名称', '从当前皮肤复制', {
            confirmButtonText: '创建',
            cancelButtonText: '取消',
            inputPlaceholder: '例如：我的自定义主题',
            inputValidator: (value) => (value && value.trim() ? true : '请输入皮肤名称')
        })
        name = result.value.trim()
    } catch {
        return
    }
    try {
        const data = await skinApi.get(activeId)
        if (!data) return
        const json = data.skinJson
        json.name = name
        delete (json as unknown as Record<string, unknown>).id
        const info = await skinApi.create({ name, skinJson: JSON.stringify(json) })
        ElMessage.success(`皮肤「${info.name}」已创建`)
        await refresh()
        handleEdit(info.id)
    } catch {
        // invokeCommand 已弹出错误提示
    }
}

const aiGenerating = ref(false)

const handleAiGenerate = async () => {
    let description = ''
    try {
        const result = await ElMessageBox.prompt('描述你想要的皮肤风格，例如：赛博朋克风格的深色主题', 'AI 生成皮肤', {
            confirmButtonText: '生成',
            cancelButtonText: '取消',
            inputPlaceholder: '请输入风格描述',
            inputValidator: (value) => (value && value.trim() ? true : '请输入风格描述')
        })
        description = result.value.trim()
    } catch {
        return
    }
    aiGenerating.value = true
    try {
        const info = await skinApi.aiGenerate({ description })
        ElMessage.success(`皮肤「${info.name}」已生成并激活`)
        await refresh()
    } catch {
        // invokeCommand 已弹出错误提示
    } finally {
        aiGenerating.value = false
    }
}

onMounted(async () => {
    // 激活皮肤已在 main.ts 启动时初始化，变更由 skin-changed 事件监听处理，这里只刷新列表
    await refresh()
})
</script>

<template>
    <div class="skin-settings-panel">
        <SkinMarketPanel v-if="view === 'market'" @back="view = 'installed'" @installed="refresh" />
        <template v-else>
            <div class="panel-toolbar">
                <div class="panel-title">皮肤</div>
                <div class="panel-actions">
                    <el-dropdown size="small" @command="(cmd: string) => cmd === 'blank' ? handleCreateBlank() : handleCreateFromCurrent()">
                        <el-button size="small" type="success" :icon="MagicStick">新建皮肤</el-button>
                        <template #dropdown>
                            <el-dropdown-menu>
                                <el-dropdown-item command="blank">空白模板</el-dropdown-item>
                                <el-dropdown-item command="copy">从当前皮肤复制</el-dropdown-item>
                            </el-dropdown-menu>
                        </template>
                    </el-dropdown>
                    <el-button size="small" :icon="Upload" @click="handleImport">本地导入</el-button>
                    <el-button
                        v-if="personAi.has('skinMarket')"
                        size="small"
                        :icon="ShoppingBag"
                        :disabled="!personAi.loggedIn"
                        :title="personAi.loggedIn ? '' : '登录 Person-AI 后可用'"
                        @click="view = 'market'"
                    >皮肤市场</el-button>
                    <el-button size="small" type="primary" :loading="aiGenerating" @click="handleAiGenerate">AI 生成皮肤</el-button>
                </div>
            </div>
            <div v-loading="skinStore.isLoading" class="skin-grid">
                <div
                    v-for="skin in skinStore.installedSkins"
                    :key="skin.id"
                    class="skin-card"
                    :class="{ active: skin.id === skinStore.activeSkinId }"
                >
                    <div class="skin-preview">
                        <img v-if="hasRemotePreview(skin)" :src="skin.previewUrl" :alt="skin.name" />
                        <img v-else-if="skinStore.previewUrlCache[skin.id]" :src="skinStore.previewUrlCache[skin.id]" :alt="skin.name" />
                        <div
                            v-else
                            class="skin-preview-placeholder"
                            :style="{ background: placeholderColors[skin.id] || '#c0c4cc' }"
                        />
                        <span v-if="skin.id === skinStore.activeSkinId" class="active-badge">使用中</span>
                        <el-tooltip v-if="skin.error" :content="skin.error" placement="top" :show-after="200">
                            <span class="error-badge">配置损坏</span>
                        </el-tooltip>
                    </div>
                    <div class="skin-meta">
                        <div class="skin-name" :title="skin.name">
                            {{ skin.name }}
                            <span v-if="skin.tagline" class="skin-tagline">{{ skin.tagline }}</span>
                        </div>
                        <div class="skin-version">{{ skin.version ? `v${skin.version}` : '' }}</div>
                    </div>
                    <div class="skin-ops">
                        <el-button
                            size="small"
                            type="primary"
                            :icon="Check"
                            :disabled="skin.id === skinStore.activeSkinId || !!skin.error"
                            :loading="applyingId === skin.id"
                            @click="handleApply(skin.id)"
                        >
                            应用
                        </el-button>
                        <el-button size="small" @click="handleEdit(skin.id)">编辑</el-button>
                        <el-button size="small" @click="handleExport(skin.id)">导出</el-button>
                        <el-button v-if="!skin.isBuiltin" size="small" @click="handleUninstall(skin.id, skin.name)">卸载</el-button>
                    </div>
                </div>
                <el-empty v-if="!skinStore.isLoading && !skinStore.installedSkins.length" description="暂无已安装皮肤" />
            </div>
        </template>
        <SkinEditorDialog
            v-model="editorVisible"
            :skin-id="editorSkinId"
            @saved="refresh"
        />
    </div>
</template>

<style lang="scss" scoped>
.skin-settings-panel {
    display: flex;
    flex-direction: column;
    min-height: 0;
}

.panel-toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 14px;
}

.panel-title {
    font-size: var(--app-font-size-lg);
    font-weight: 700;
    color: var(--el-text-color-primary);
}

.panel-actions {
    display: flex;
    gap: 8px;
}

.skin-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
    gap: 14px;
}

.skin-card {
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-card);
    overflow: hidden;
    background: var(--el-fill-color-blank);
    transition: border-color 0.18s ease;

    &:hover {
        border-color: var(--app-line-dark);
    }

    &.active {
        border-color: var(--el-color-primary);
    }
}

.skin-preview {
    position: relative;
    height: 110px;
    background: var(--el-fill-color-light);

    img {
        width: 100%;
        height: 100%;
        object-fit: cover;
        display: block;
    }
}

.skin-preview-placeholder {
    width: 100%;
    height: 100%;
}

.active-badge {
    position: absolute;
    top: 8px;
    right: 8px;
    padding: 2px 8px;
    font-size: var(--app-font-size-xs);
    color: var(--app-white);
    background: var(--el-color-primary);
    border-radius: var(--app-radius-xs);
}

.error-badge {
    position: absolute;
    top: 8px;
    left: 8px;
    padding: 2px 8px;
    font-size: var(--app-font-size-xs);
    color: var(--app-white);
    background: var(--el-color-danger);
    border-radius: var(--app-radius-xs);
}

.skin-meta {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    padding: 10px 12px 4px;
}

.skin-name {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-size: var(--app-font-size-base);
    font-weight: 600;
    color: var(--el-text-color-primary);
    overflow: hidden;
    white-space: nowrap;
}

.skin-tagline {
    flex-shrink: 0;
    padding: 1px 6px;
    font-size: var(--app-font-size-xs);
    font-weight: 400;
    color: var(--el-color-primary);
    background: var(--el-color-primary-light-9);
    border-radius: var(--app-radius-xs);
}

.skin-version {
    font-size: var(--app-font-size-xs);
    color: var(--el-text-color-secondary);
    flex-shrink: 0;
}

.skin-ops {
    display: flex;
    gap: 6px;
    padding: 8px 12px 12px;

    .el-button {
        margin-left: 0;
        min-height: 34px;
        padding: 0 10px !important;
        border-radius: var(--app-radius-sm) !important;
        font-size: var(--app-font-size-sm);
        font-weight: 500;
    }
}
</style>
