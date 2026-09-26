<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import skinApi from '@/api/moudels/skin'
import type { SkinJson, SkinResources } from '@/api/moudels/skin'

const props = defineProps<{
    modelValue: boolean
    skinId: string
}>()

const emit = defineEmits<{
    (e: 'update:modelValue', value: boolean): void
    (e: 'saved'): void
}>()

const loading = ref(false)
const saving = ref(false)
const form = ref({
    name: '',
    version: '1.0.0',
    author: '',
    description: '',
    tagsStr: ''
})
const colors = ref<Record<string, string>>({})
const isNewSkin = ref(false)

const bgAreas = [
    { key: 'app', label: '整个应用', hint: '建议 16:10，如 1920×1200' },
    { key: 'chat', label: '聊天区', hint: '建议 4:3，如 1600×1200' },
    { key: 'sidebar', label: '左侧栏', hint: '竖图约 2:5，如 560×1400' },
    { key: 'titlebar', label: '标题栏', hint: '细长横图约 40:1，如 1280×32' },
    { key: 'input', label: '输入框区域', hint: '宽幅横图约 6:1，如 1800×300' }
]
const backgrounds = ref<Record<string, string>>({})
const bgPreviews = ref<Record<string, string>>({})
const bgBlobUrls = new Set<string>()
const bgFileInput = ref<HTMLInputElement | null>(null)
const pendingBgKey = ref('')
const originalLayout = ref<Record<string, string> | undefined>()
const originalResources = ref<SkinResources | undefined>()

const httpUrlPattern = /^https?:\/\//i
const MAX_BG_FILE_BYTES = 20 * 1024 * 1024

const colorGroups = computed(() => {
    const all = colors.value
    const groups: { label: string, prefix: string, items: { key: string, value: string }[] }[] = [
        { label: '主色系', prefix: '--el-color-primary', items: [] },
        { label: '背景色', prefix: '--el-bg-color', items: [] },
        { label: '填充色', prefix: '--el-fill-color', items: [] },
        { label: '文字色', prefix: '--el-text-color', items: [] },
        { label: '边框色', prefix: '--el-border-color', items: [] },
        { label: '其他', prefix: '', items: [] }
    ]
    for (const [key, value] of Object.entries(all)) {
        let matched = false
        for (const group of groups) {
            if (group.prefix && key.startsWith(group.prefix)) {
                group.items.push({ key, value })
                matched = true
                break
            }
        }
        if (!matched) {
            groups[groups.length - 1].items.push({ key, value })
        }
    }
    return groups.filter(g => g.items.length > 0)
})

const visible = computed({
    get: () => props.modelValue,
    set: (v) => emit('update:modelValue', v)
})

watch(() => props.modelValue, async (val) => {
    if (!val) {
        bgBlobUrls.forEach(url => URL.revokeObjectURL(url))
        bgBlobUrls.clear()
        bgPreviews.value = {}
        return
    }
    await loadSkin()
})

const loadSkin = async () => {
    loading.value = true
    try {
        if (props.skinId) {
            const data = await skinApi.get(props.skinId)
            if (!data) return
            isNewSkin.value = false
            const json = data.skinJson
            form.value = {
                name: json.name || '',
                version: json.version || '1.0.0',
                author: json.author || '',
                description: json.description || '',
                tagsStr: (json.tags || []).join(', ')
            }
            colors.value = { ...(json.colors || {}) }
            originalLayout.value = json.layout ? { ...json.layout } : undefined
            originalResources.value = json.resources ? JSON.parse(JSON.stringify(json.resources)) : undefined
            backgrounds.value = { ...(json.resources?.backgrounds || {}) }
            await Promise.all(bgAreas.map(area => loadBgPreview(area.key)))
        }
    } finally {
        loading.value = false
    }
}

const setBgPreview = (key: string, url: string, isBlob: boolean) => {
    const old = bgPreviews.value[key]
    if (old && bgBlobUrls.has(old)) {
        URL.revokeObjectURL(old)
        bgBlobUrls.delete(old)
    }
    if (isBlob) bgBlobUrls.add(url)
    bgPreviews.value[key] = url
}

const loadBgPreview = async (key: string) => {
    const path = (backgrounds.value[key] || '').trim()
    if (!path) {
        const old = bgPreviews.value[key]
        if (old && bgBlobUrls.has(old)) {
            URL.revokeObjectURL(old)
            bgBlobUrls.delete(old)
        }
        delete bgPreviews.value[key]
        return
    }
    if (httpUrlPattern.test(path)) {
        setBgPreview(key, path, false)
        return
    }
    try {
        const bytes = await skinApi.readResource(props.skinId, path)
        const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)]))
        setBgPreview(key, url, true)
    } catch {
        delete bgPreviews.value[key]
    }
}

const handleBgPathChange = async (key: string) => {
    const value = (backgrounds.value[key] || '').trim()
    if (!value) {
        delete backgrounds.value[key]
    } else {
        backgrounds.value[key] = value
    }
    await loadBgPreview(key)
}

const pickBgImage = (key: string) => {
    pendingBgKey.value = key
    bgFileInput.value?.click()
}

const handleBgFileChange = async (e: Event) => {
    const input = e.target as HTMLInputElement
    const file = input.files?.[0]
    input.value = ''
    if (!file) return
    if (file.size > MAX_BG_FILE_BYTES) {
        ElMessage.warning('图片大小不能超过 20MB')
        return
    }
    const key = pendingBgKey.value
    if (!key) return
    const ext = (file.name.match(/\.(png|jpe?g|webp|gif|svg)$/i)?.[0] || '.png').toLowerCase()
    const path = `resources/images/bg-${key}${ext}`
    try {
        const bytes = Array.from(new Uint8Array(await file.arrayBuffer()))
        await skinApi.writeResource({ id: props.skinId, path, bytes })
        backgrounds.value[key] = path
        await loadBgPreview(key)
    } catch {
        // invokeCommand 已弹出错误提示
    }
}

const buildSkinJson = (): SkinJson => {
    const tags = form.value.tagsStr
        .split(/[,，]/)
        .map(s => s.trim())
        .filter(Boolean)
    const resources: SkinResources = { ...(originalResources.value || {}) }
    const bgEntries = Object.entries(backgrounds.value).filter(([, v]) => v.trim())
    if (bgEntries.length) {
        resources.backgrounds = Object.fromEntries(bgEntries)
    } else {
        delete resources.backgrounds
    }
    return {
        id: props.skinId,
        name: form.value.name,
        version: form.value.version,
        author: form.value.author || undefined,
        description: form.value.description || undefined,
        tags: tags.length ? tags : undefined,
        colors: { ...colors.value },
        layout: originalLayout.value,
        resources: Object.keys(resources).length ? resources : undefined
    }
}

const collectLocalResourcePaths = (resources?: SkinResources): string[] => {
    if (!resources) return []
    const paths: string[] = []
    const push = (p?: string) => {
        if (p && !httpUrlPattern.test(p)) paths.push(p)
    }
    Object.values(resources.backgrounds || {}).forEach(push)
    ;(resources.fonts || []).forEach(f => push(f.file))
    Object.values(resources.sounds || {}).forEach(push)
    Object.values(resources.icons || {}).forEach(push)
    return [...new Set(paths)]
}

const handleSave = async () => {
    if (!form.value.name.trim()) {
        ElMessage.warning('请输入皮肤名称')
        return
    }
    if (!form.value.version.trim()) {
        ElMessage.warning('请输入版本号')
        return
    }
    saving.value = true
    try {
        const json = buildSkinJson()
        await skinApi.save({ id: props.skinId, skinJson: JSON.stringify(json) })
        ElMessage.success('皮肤已保存')
        emit('saved')
        visible.value = false
    } catch {
        // invokeCommand 已弹出错误提示
    } finally {
        saving.value = false
    }
}

const handleSaveAsNew = async () => {
    if (!form.value.name.trim()) {
        ElMessage.warning('请输入皮肤名称')
        return
    }
    saving.value = true
    try {
        const json = buildSkinJson()
        delete (json as unknown as Record<string, unknown>).id
        const info = await skinApi.create({ name: form.value.name, skinJson: JSON.stringify(json) })
        for (const path of collectLocalResourcePaths(json.resources)) {
            try {
                const bytes = await skinApi.readResource(props.skinId, path)
                await skinApi.writeResource({ id: info.id, path, bytes })
            } catch {
                // 单个资源拷贝失败不阻塞另存流程
            }
        }
        ElMessage.success(`皮肤「${info.name}」已创建`)
        emit('saved')
        visible.value = false
    } catch {
        // invokeCommand 已弹出错误提示
    } finally {
        saving.value = false
    }
}

const toHex = (val: string): string => {
    if (!val) return '#000000'
    if (val.startsWith('#') && (val.length === 7 || val.length === 4)) return val
    if (val.startsWith('#') && val.length === 9) return val.slice(0, 7)
    const rgbaMatch = val.match(/rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)/)
    if (rgbaMatch) {
        const r = parseInt(rgbaMatch[1]).toString(16).padStart(2, '0')
        const g = parseInt(rgbaMatch[2]).toString(16).padStart(2, '0')
        const b = parseInt(rgbaMatch[3]).toString(16).padStart(2, '0')
        return `#${r}${g}${b}`
    }
    return '#000000'
}

const handleColorPickerChange = (key: string, hex: string) => {
    const original = colors.value[key] || ''
    if (original.startsWith('rgba')) {
        const match = original.match(/rgba?\(\s*\d+\s*,\s*\d+\s*,\s*\d+\s*,\s*([\d.]+)\s*\)/)
        const alpha = match ? match[1] : '1'
        const r = parseInt(hex.slice(1, 3), 16)
        const g = parseInt(hex.slice(3, 5), 16)
        const b = parseInt(hex.slice(5, 7), 16)
        colors.value[key] = `rgba(${r}, ${g}, ${b}, ${alpha})`
    } else {
        colors.value[key] = hex
    }
}
</script>

<template>
    <el-dialog
        v-model="visible"
        :title="isNewSkin ? '新建皮肤' : `编辑皮肤 - ${props.skinId}`"
        width="720px"
        top="8vh"
        destroy-on-close
    >
        <div v-loading="loading" class="skin-editor">
            <div class="editor-section">
                <div class="section-title">基本信息</div>
                <el-form label-width="80px" size="default">
                    <el-form-item label="皮肤ID">
                        <el-input :model-value="props.skinId" disabled />
                    </el-form-item>
                    <el-form-item label="名称" required>
                        <el-input v-model="form.name" placeholder="请输入皮肤名称" />
                    </el-form-item>
                    <el-form-item label="版本" required>
                        <el-input v-model="form.version" placeholder="例如 1.0.0" />
                    </el-form-item>
                    <el-form-item label="作者">
                        <el-input v-model="form.author" placeholder="可选" />
                    </el-form-item>
                    <el-form-item label="描述">
                        <el-input v-model="form.description" type="textarea" :rows="2" placeholder="可选" />
                    </el-form-item>
                    <el-form-item label="标签">
                        <el-input v-model="form.tagsStr" placeholder="逗号分隔，例如：深色, 简约" />
                    </el-form-item>
                </el-form>
            </div>

            <div class="editor-section">
                <div class="section-title">颜色变量</div>
                <div v-for="group in colorGroups" :key="group.label" class="color-group">
                    <div class="group-label">{{ group.label }}</div>
                    <div v-for="item in group.items" :key="item.key" class="color-row">
                        <span class="color-var-name" :title="item.key">{{ item.key }}</span>
                        <div class="color-inputs">
                            <input
                                type="color"
                                :value="toHex(item.value)"
                                class="color-picker"
                                @input="(e) => handleColorPickerChange(item.key, (e.target as HTMLInputElement).value)"
                            />
                            <el-input
                                v-model="colors[item.key]"
                                size="small"
                                class="color-text-input"
                                placeholder="颜色值"
                            />
                        </div>
                    </div>
                </div>
                <el-empty v-if="!colorGroups.length && !loading" description="暂无颜色变量" :image-size="60" />
            </div>

            <div class="editor-section">
                <div class="section-title">背景图片</div>
                <div class="section-tip">
                    图片以 cover 方式居中铺满，超出区域的部分会被裁剪，请按各区域建议比例选图；支持 PNG / JPG / WebP / GIF / SVG，单张不超过 20MB。
                </div>
                <div v-for="area in bgAreas" :key="area.key" class="bg-row">
                    <div class="bg-area">
                        <span class="bg-area-label">{{ area.label }}</span>
                        <span class="bg-area-hint">{{ area.hint }}</span>
                    </div>
                    <div class="bg-preview">
                        <img v-if="bgPreviews[area.key]" :src="bgPreviews[area.key]" alt="" />
                        <span v-else class="bg-preview-empty">无</span>
                    </div>
                    <el-input
                        :model-value="backgrounds[area.key] || ''"
                        size="small"
                        class="bg-path-input"
                        placeholder="图片URL 或 resources/ 路径"
                        clearable
                        @update:model-value="(v: string) => backgrounds[area.key] = v"
                        @change="() => handleBgPathChange(area.key)"
                        @clear="() => handleBgPathChange(area.key)"
                    />
                    <el-button size="small" @click="pickBgImage(area.key)">选择图片</el-button>
                </div>
                <input
                    ref="bgFileInput"
                    type="file"
                    accept="image/png,image/jpeg,image/webp,image/gif,image/svg+xml"
                    class="bg-file-input"
                    @change="handleBgFileChange"
                />
            </div>
        </div>

        <template #footer>
            <div class="editor-footer">
                <el-button @click="visible = false">取消</el-button>
                <el-button v-if="!isNewSkin" @click="handleSaveAsNew">另存为新皮肤</el-button>
                <el-button type="primary" :loading="saving" @click="handleSave">保存</el-button>
            </div>
        </template>
    </el-dialog>
</template>

<style lang="scss" scoped>
.skin-editor {
    max-height: 65vh;
    overflow-y: auto;
    padding-right: 4px;
}

.editor-section {
    margin-bottom: 20px;
}

.section-title {
    font-size: 14px;
    font-weight: 600;
    color: var(--el-text-color-primary);
    margin-bottom: 12px;
    padding-left: 2px;
}

.color-group {
    margin-bottom: 14px;
}

.group-label {
    font-size: 12px;
    font-weight: 600;
    color: var(--el-text-color-secondary);
    margin-bottom: 6px;
    padding-left: 2px;
}

.color-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 4px 0;

    & + & {
        border-top: 1px solid var(--el-border-color-lighter);
    }
}

.color-var-name {
    flex: 0 0 220px;
    font-size: 12px;
    font-family: monospace;
    color: var(--el-text-color-regular);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
}

.color-inputs {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 1;
}

.color-picker {
    width: 32px;
    height: 32px;
    padding: 0;
    border: 1px solid var(--el-border-color);
    border-radius: 6px;
    cursor: pointer;
    background: none;

    &::-webkit-color-swatch-wrapper {
        padding: 2px;
    }

    &::-webkit-color-swatch {
        border: none;
        border-radius: 4px;
    }
}

.color-text-input {
    flex: 1;
}

.section-tip {
    font-size: 12px;
    color: var(--el-text-color-secondary);
    line-height: 1.5;
    margin-bottom: 10px;
    padding-left: 2px;
}

.bg-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 0;

    & + & {
        border-top: 1px solid var(--el-border-color-lighter);
    }
}

.bg-area {
    flex: 0 0 128px;
    display: flex;
    flex-direction: column;
    gap: 2px;
}

.bg-area-label {
    font-size: 12px;
    color: var(--el-text-color-regular);
}

.bg-area-hint {
    font-size: 12px;
    color: var(--el-text-color-placeholder);
}

.bg-preview {
    flex: 0 0 56px;
    width: 56px;
    height: 36px;
    border: 1px solid var(--el-border-color);
    border-radius: 6px;
    overflow: hidden;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--el-fill-color-light);

    img {
        width: 100%;
        height: 100%;
        object-fit: cover;
    }
}

.bg-preview-empty {
    font-size: 12px;
    color: var(--el-text-color-placeholder);
}

.bg-path-input {
    flex: 1;
}

.bg-file-input {
    display: none;
}

.editor-footer {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
}
</style>
