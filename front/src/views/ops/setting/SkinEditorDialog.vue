<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import skinApi from '@/api/moudels/skin'
import type { SkinJson, SkinResources } from '@/api/moudels/skin'
import { Picture, Close, DocumentAdd, Check, QuestionFilled } from '@element-plus/icons-vue'
import { guessMime } from '@/utils/skinEngine'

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

/** 弹窗左侧标题导航：分区锚点 + 滚动高亮 */
const NAV_SECTIONS = [
    { key: 'basic', label: '基本信息' },
    { key: 'colors', label: '颜色变量' },
    { key: 'fonts', label: '字体变量' },
    { key: 'backgrounds', label: '背景图片' },
    { key: 'texts', label: '品牌文案' },
    { key: 'images', label: '品牌图片' }
]
const editorRef = ref<HTMLElement | null>(null)
const activeSection = ref('basic')
let navLockUntil = 0

const scrollToSection = (key: string) => {
    const container = editorRef.value
    if (!container) return
    activeSection.value = key
    // 平滑滚动期间挂起 scrollspy，避免高亮在途中跳到途经分区
    navLockUntil = Date.now() + 1000
    const target = container.querySelector<HTMLElement>(`[data-section="${key}"]`)
    if (target) container.scrollTo({ top: Math.max(target.offsetTop - 12, 0), behavior: 'smooth' })
}

const handleEditorScroll = () => {
    const container = editorRef.value
    if (!container || Date.now() < navLockUntil) return
    let current = NAV_SECTIONS[0].key
    container.querySelectorAll<HTMLElement>('[data-section]').forEach((el) => {
        if (el.offsetTop <= container.scrollTop + 48) current = el.dataset.section || current
    })
    activeSection.value = current
}

const bgAreas = [
    { key: 'app', label: '整个应用', hint: '建议 16:10，如 1920×1200' },
    { key: 'chat', label: '聊天区（对话页）', hint: '对话页背景，建议 ≥16:9 横图，如 1920×1080' },
    { key: 'sidebar', label: '左侧栏', hint: '会透到品牌区/菜单/Quest 列表之下，竖图约 2:5，如 560×1400' },
    { key: 'page', label: '功能页面', hint: '仪表盘/服务器/系统配置等页面背景，建议 ≥16:9 横图' }
]
const backgrounds = ref<Record<string, string>>({})
const bgPreviews = ref<Record<string, string>>({})
const bgBlobUrls = new Set<string>()
const bgFileInput = ref<HTMLInputElement | null>(null)
const pendingBgKey = ref('')
const originalLayout = ref<Record<string, string> | undefined>()
const originalResources = ref<SkinResources | undefined>()

/** 品牌图片（resources.images）：首页横幅与拍立得照片 */
const imageAreas = [
    { key: 'banner', label: '品牌横幅', hint: '约 21:6 横图，如 1680×480' },
    { key: 'polaroid', label: '拍立得照片', hint: '近方形小图，如 400×420' }
]
const images = ref<Record<string, string>>({})
const imagePreviews = ref<Record<string, string>>({})
const imageFileInput = ref<HTMLInputElement | null>(null)
const pendingImageKey = ref('')

/** 品牌文案（texts）：与后端 validate_texts 的 key 白名单和长度上限保持一致 */
const TEXT_FIELDS: { key: string, label: string, max: number, hint: string }[] = [
    { key: 'heroTitle', label: '横幅主标语', max: 60, hint: '叠加在首页横幅图上' },
    { key: 'heroSubtitle', label: '横幅副标语', max: 120, hint: '' },
    { key: 'slogan', label: '右上角口号', max: 60, hint: '' },
    { key: 'tagline', label: '皮肤副标题', max: 60, hint: '显示在皮肤卡片名称旁' },
    { key: 'inputPlaceholder', label: '输入框占位文案', max: 120, hint: '' },
    { key: 'watermark', label: '平铺水印文字', max: 40, hint: '全应用斜向平铺' },
    { key: 'polaroidCaption', label: '拍立得题字', max: 60, hint: '' }
]
const texts = ref<Record<string, string>>({})
const originalTexts = ref<Record<string, string> | undefined>()
const originalPreview = ref<string | undefined>()

const httpUrlPattern = /^https?:\/\//i
const MAX_BG_FILE_BYTES = 20 * 1024 * 1024

const FONT_DEFAULTS: Record<string, string> = {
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
const FONT_VARS: { key: string, label: string }[] = [
    { key: '--app-font-family', label: '全局字体' },
    { key: '--app-code-font-family', label: '等宽字体' },
    { key: '--app-font-size-xs', label: '辅助小字 / 标签' },
    { key: '--app-font-size-sm', label: '控件 / 辅助正文' },
    { key: '--app-font-size-content', label: '聊天 / 编辑器正文' },
    { key: '--app-font-size-base', label: '全局默认正文' },
    { key: '--app-font-size-md', label: '中等强调' },
    { key: '--app-font-size-lg', label: '工具栏 / 面板 / 弹窗标题' },
    { key: '--app-font-size-stat', label: '数据大数字' },
    { key: '--app-font-size-title', label: '卡片标题' },
    { key: '--app-font-size-main', label: '页面主标题' },
    { key: '--app-font-weight-bold', label: '标题字重' }
]
const defaultFontValue = (key: string): string => FONT_DEFAULTS[key] || ''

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
        if (key.startsWith('--app-font')) continue // 字体变量由「字体变量」区块管理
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
        imagePreviews.value = {}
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
            originalPreview.value = json.preview
            originalTexts.value = json.texts ? { ...json.texts } : undefined
            texts.value = {}
            for (const f of TEXT_FIELDS) {
                const value = json.texts?.[f.key]
                if (value) texts.value[f.key] = value
            }
            backgrounds.value = { ...(json.resources?.backgrounds || {}) }
            images.value = { ...(json.resources?.images || {}) }
            await Promise.all([
                ...bgAreas.map(area => loadBgPreview(area.key)),
                ...imageAreas.map(area => loadImagePreview(area.key))
            ])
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
        // Blob 必须携带 MIME 类型：SVG 无类型时 <img> 会拒绝渲染（PNG/JPG 可内容嗅探，SVG 不行）
        const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: guessMime(path) }))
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

const loadImagePreview = async (key: string) => {
    const path = (images.value[key] || '').trim()
    if (!path) {
        const old = imagePreviews.value[key]
        if (old && bgBlobUrls.has(old)) {
            URL.revokeObjectURL(old)
            bgBlobUrls.delete(old)
        }
        delete imagePreviews.value[key]
        return
    }
    if (httpUrlPattern.test(path)) {
        imagePreviews.value[key] = path
        return
    }
    try {
        const bytes = await skinApi.readResource(props.skinId, path)
        // 同 loadBgPreview：Blob 需携带 MIME 类型，否则 SVG 预览不渲染
        const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: guessMime(path) }))
        bgBlobUrls.add(url)
        imagePreviews.value[key] = url
    } catch {
        delete imagePreviews.value[key]
    }
}

const handleImagePathChange = async (key: string) => {
    const value = (images.value[key] || '').trim()
    if (!value) {
        delete images.value[key]
    } else {
        images.value[key] = value
    }
    await loadImagePreview(key)
}

const pickImage = (key: string) => {
    pendingImageKey.value = key
    imageFileInput.value?.click()
}

const handleImageFileChange = async (e: Event) => {
    const input = e.target as HTMLInputElement
    const file = input.files?.[0]
    input.value = ''
    if (!file) return
    if (file.size > MAX_BG_FILE_BYTES) {
        ElMessage.warning('图片大小不能超过 20MB')
        return
    }
    const key = pendingImageKey.value
    if (!key) return
    const ext = (file.name.match(/\.(png|jpe?g|webp|gif|svg)$/i)?.[0] || '.png').toLowerCase()
    const path = `resources/images/${key}${ext}`
    try {
        const bytes = Array.from(new Uint8Array(await file.arrayBuffer()))
        await skinApi.writeResource({ id: props.skinId, path, bytes })
        images.value[key] = path
        await loadImagePreview(key)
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
    const imageEntries = Object.entries(images.value).filter(([, v]) => v.trim())
    if (imageEntries.length) {
        resources.images = Object.fromEntries(imageEntries)
    } else {
        delete resources.images
    }
    // 品牌文案：以原 texts 为底，回填编辑值；编辑器里清空的 key 视为删除，其余未知 key 原样保留
    const mergedTexts: Record<string, string> = { ...(originalTexts.value || {}) }
    for (const f of TEXT_FIELDS) {
        const value = (texts.value[f.key] || '').trim()
        if (value) {
            mergedTexts[f.key] = value
        } else {
            delete mergedTexts[f.key]
        }
    }
    const finalTexts = Object.keys(mergedTexts).length ? mergedTexts : undefined
    return {
        id: props.skinId,
        name: form.value.name,
        version: form.value.version,
        author: form.value.author || undefined,
        description: form.value.description || undefined,
        tags: tags.length ? tags : undefined,
        preview: originalPreview.value,
        colors: { ...colors.value },
        layout: originalLayout.value,
        texts: finalTexts,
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
    Object.values(resources.images || {}).forEach(push)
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
        delete (json as Record<string, unknown>).id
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
        width="min(1080px, 92vw)"
        top="4vh"
        destroy-on-close
    >
        <div class="skin-editor-layout">
            <aside class="editor-nav">
                <div
                    v-for="nav in NAV_SECTIONS"
                    :key="nav.key"
                    class="editor-nav-item"
                    :class="{ active: activeSection === nav.key }"
                    @click="scrollToSection(nav.key)"
                >
                    {{ nav.label }}
                </div>
            </aside>
            <div ref="editorRef" v-loading="loading" class="skin-editor" @scroll="handleEditorScroll">
            <div data-section="basic" class="editor-section">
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

            <div data-section="colors" class="editor-section">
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

            <div data-section="fonts" class="editor-section">
                <div class="section-title">
                    字体变量
                    <el-tooltip
                        content="留空表示使用应用默认字体；填写后写入皮肤 colors，切换皮肤时字体随皮肤切换。"
                        placement="top"
                        popper-style="max-width: 360px"
                    >
                        <el-icon class="section-help"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </div>
                <div v-for="fv in FONT_VARS" :key="fv.key" class="font-row">
                    <div class="font-meta">
                        <span class="color-var-name" :title="fv.key">{{ fv.key }}</span>
                        <span class="font-label">{{ fv.label }} · 默认 {{ defaultFontValue(fv.key) }}</span>
                    </div>
                    <el-input
                        v-model="colors[fv.key]"
                        size="small"
                        class="font-text-input"
                        :placeholder="defaultFontValue(fv.key)"
                        clearable
                    />
                </div>
            </div>

            <div data-section="backgrounds" class="editor-section">
                <div class="section-title">
                    背景图片
                    <el-tooltip
                        content="图片以 cover 方式居中铺满，超出区域的部分会被裁剪，请按各区域建议比例选图；聊天区背景之上仍会叠加消息气泡与内容卡片，建议选低对比、低饱和的图，避免干扰阅读。支持 PNG / JPG / WebP / GIF / SVG，单张不超过 20MB。"
                        placement="top"
                        popper-style="max-width: 360px"
                    >
                        <el-icon class="section-help"><QuestionFilled /></el-icon>
                    </el-tooltip>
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
                    <el-button size="small" :icon="Picture" @click="pickBgImage(area.key)">选择图片</el-button>
                </div>
                <input
                    ref="bgFileInput"
                    type="file"
                    accept="image/png,image/jpeg,image/webp,image/gif,image/svg+xml"
                    class="bg-file-input"
                    @change="handleBgFileChange"
                />
            </div>
            <div data-section="texts" class="editor-section">
                <div class="section-title">
                    品牌文案
                    <el-tooltip
                        content="让皮肤像「联名定制款」：横幅标语、口号、输入框专属提示语与全应用平铺水印。留空表示不启用。"
                        placement="top"
                        popper-style="max-width: 360px"
                    >
                        <el-icon class="section-help"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </div>
                <div v-for="f in TEXT_FIELDS" :key="f.key" class="text-row">
                    <div class="font-meta">
                        <span class="color-var-name" :title="`texts.${f.key}`">{{ f.label }}</span>
                        <span class="font-label">{{ f.hint || `texts.${f.key}` }} · 最多 {{ f.max }} 字</span>
                    </div>
                    <el-input
                        v-model="texts[f.key]"
                        size="small"
                        class="font-text-input"
                        :maxlength="f.max"
                        :placeholder="`texts.${f.key}`"
                        clearable
                    />
                </div>
            </div>

            <div data-section="images" class="editor-section">
                <div class="section-title">
                    品牌图片
                    <el-tooltip
                        content="品牌横幅与拍立得照片作为皮肤品牌资源随皮肤保存（应用内按需展示）。支持 PNG / JPG / WebP / GIF / SVG，单张不超过 20MB。"
                        placement="top"
                        popper-style="max-width: 360px"
                    >
                        <el-icon class="section-help"><QuestionFilled /></el-icon>
                    </el-tooltip>
                </div>
                <div v-for="area in imageAreas" :key="area.key" class="bg-row">
                    <div class="bg-area">
                        <span class="bg-area-label">{{ area.label }}</span>
                        <span class="bg-area-hint">{{ area.hint }}</span>
                    </div>
                    <div class="bg-preview">
                        <img v-if="imagePreviews[area.key]" :src="imagePreviews[area.key]" alt="" />
                        <span v-else class="bg-preview-empty">无</span>
                    </div>
                    <el-input
                        :model-value="images[area.key] || ''"
                        size="small"
                        class="bg-path-input"
                        placeholder="图片URL 或 resources/ 路径"
                        clearable
                        @update:model-value="(v: string) => images[area.key] = v"
                        @change="() => handleImagePathChange(area.key)"
                        @clear="() => handleImagePathChange(area.key)"
                    />
                    <el-button size="small" :icon="Picture" @click="pickImage(area.key)">选择图片</el-button>
                </div>
                <input
                    ref="imageFileInput"
                    type="file"
                    accept="image/png,image/jpeg,image/webp,image/gif,image/svg+xml"
                    class="bg-file-input"
                    @change="handleImageFileChange"
                />
            </div>
            </div>
        </div>

        <template #footer>
            <div class="editor-footer">
                <el-button :icon="Close" @click="visible = false">取消</el-button>
                <el-button v-if="!isNewSkin" :icon="DocumentAdd" @click="handleSaveAsNew">另存为新皮肤</el-button>
                <el-button type="primary" :icon="Check" :loading="saving" @click="handleSave">保存</el-button>
            </div>
        </template>
    </el-dialog>
</template>

<style lang="scss" scoped>
.skin-editor-layout {
    display: flex;
    gap: 16px;
    min-height: 0;
}

.editor-nav {
    flex: 0 0 120px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 4px 12px 4px 0;
    border-right: 1px solid var(--el-border-color-lighter);
}

.editor-nav-item {
    padding: 7px 10px;
    font-size: var(--app-font-size-sm);
    color: var(--el-text-color-regular);
    border-radius: 6px;
    cursor: pointer;
    user-select: none;
    transition: background 0.15s ease, color 0.15s ease;

    &:hover {
        color: var(--el-color-primary);
        background: var(--el-fill-color-light);
    }

    &.active {
        color: var(--el-color-primary);
        font-weight: 600;
        background: var(--el-color-primary-light-9);
    }
}

.skin-editor {
    position: relative;
    flex: 1;
    min-width: 0;
    max-height: calc(92vh - 140px);
    overflow-y: auto;
    padding-right: 4px;
}

.editor-section {
    margin-bottom: 28px;
}

.section-title {
    font-size: var(--app-font-size-base);
    font-weight: 600;
    color: var(--el-text-color-primary);
    margin-bottom: 12px;
    padding-left: 2px;
}

.color-group {
    margin-bottom: 14px;
}

.group-label {
    font-size: var(--app-font-size-xs);
    font-weight: 600;
    color: var(--el-text-color-secondary);
    margin-bottom: 6px;
    padding-left: 2px;
}

.color-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 0;

    & + & {
        border-top: 1px solid var(--el-border-color-lighter);
    }
}

.color-var-name {
    flex: 0 0 220px;
    font-size: var(--app-font-size-xs);
    font-family: var(--app-code-font-family);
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
    max-width: 480px;
}

.font-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 0;

    & + & {
        border-top: 1px solid var(--el-border-color-lighter);
    }
}

/* 品牌文案行：与 .font-row 同构（左标签列 + 右输入框），缺失时 label 与输入框堆叠且无行距 */
.text-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 0;

    & + & {
        border-top: 1px solid var(--el-border-color-lighter);
    }
}

.font-meta {
    flex: 0 0 220px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    overflow: hidden;

    .color-var-name {
        flex: none;
    }
}

.font-label {
    font-size: var(--app-font-size-xs);
    color: var(--el-text-color-placeholder);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
}

.font-text-input {
    flex: 1;
    max-width: 480px;
}

.section-help {
    margin-left: 4px;
    font-size: 14px;
    color: var(--el-text-color-placeholder);
    cursor: help;
    vertical-align: -2px;

    &:hover {
        color: var(--el-text-color-secondary);
    }
}

.bg-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 0;

    & + & {
        border-top: 1px solid var(--el-border-color-lighter);
    }
}

.bg-area {
    flex: 0 0 150px;
    display: flex;
    flex-direction: column;
    gap: 2px;
}

.bg-area-label {
    font-size: var(--app-font-size-xs);
    color: var(--el-text-color-regular);
}

.bg-area-hint {
    font-size: var(--app-font-size-xs);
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
    font-size: var(--app-font-size-xs);
    color: var(--el-text-color-placeholder);
}

.bg-path-input {
    flex: 1;
    max-width: 480px;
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
