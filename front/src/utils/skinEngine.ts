import { reactive } from 'vue'
import skinApi from '@/api/moudels/skin'
import type { SkinData, SkinFont } from '@/api/moudels/skin'

const VARS_STYLE_ID = 'skin-vars'
const BG_STYLE_ID = 'skin-backgrounds'
const WATERMARK_ID = 'skin-watermark'

const backgroundSelectors: Record<string, string | string[]> = {
    app: '#app',
    chat: '.chat-main',
    sidebar: '.sidebar',
    page: '.ops-page'
}

/**
 * 部分目标容器的子面板自带不透明底（scoped 样式，如侧栏的品牌区/菜单/Quest 列表/底部、
 * 功能页面的内容卡片），会把父层背景图完全盖住；
 * 注入背景时需一并透明化，让父层的背景图透出来。
 * 透明化规则必须限定在页面容器（.ops-page）内：Drawer/Modal/右键菜单等同样使用
 * ops-card 的浮层会 Teleport 到 body（在 .ops-page 之外），全局透明会让抽屉/弹窗
 * 面板透出底层页面内容（星光应援等带页面背景的皮肤下右侧抽屉透明透底的根因）。
 */
const backgroundTransparentRules: Record<string, string[]> = {
    sidebar: ['.sidebar-brand', '.menu-nav', '.nav', '.sidebar-foot'],
    page: ['.ops-page .ops-card']
}

/** 皮肤品牌文案：与后端 validate_texts 的 key 白名单保持一致 */
const TEXT_KEYS = [
    'heroTitle',
    'heroSubtitle',
    'slogan',
    'tagline',
    'inputPlaceholder',
    'watermark',
    'polaroidCaption'
] as const

const forbiddenValuePattern = /url\s*\(|@import|expression\s*\(|javascript\s*:/i
const cssVarNamePattern = /^--[a-zA-Z][\w-]*$/
const httpUrlPattern = /^https?:\/\//i

const blobUrls = new Set<string>()
const loadedFontFaces: FontFace[] = []
const soundRegistry = new Map<string, HTMLAudioElement>()
const iconRegistry = reactive<Record<string, string>>({})
const imageRegistry = reactive<Record<string, string>>({})
/** 皮肤品牌文案（横幅标语/口号/输入框占位/水印/拍立得题字），按 TEXT_KEYS 白名单过滤 */
export const skinTexts = reactive<Record<string, string>>({})
let savedBodyFontFamily: string | null = null

export const skinState = reactive({ isDark: false })

const probeIsDark = () => {
    const probe = document.createElement('div')
    probe.style.cssText = 'position:absolute;visibility:hidden;pointer-events:none;background-color:var(--app-bg, #ffffff);'
    document.body.appendChild(probe)
    const color = getComputedStyle(probe).backgroundColor
    probe.remove()
    const match = color.match(/[\d.]+/g)
    if (!match || match.length < 3) return false
    const [r, g, b] = match.map(Number)
    return (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255 < 0.5
}

const mimeByExt: Record<string, string> = {
    png: 'image/png',
    jpg: 'image/jpeg',
    jpeg: 'image/jpeg',
    webp: 'image/webp',
    gif: 'image/gif',
    svg: 'image/svg+xml',
    ttf: 'font/ttf',
    otf: 'font/otf',
    woff: 'font/woff',
    woff2: 'font/woff2',
    mp3: 'audio/mpeg',
    wav: 'audio/wav',
    ogg: 'audio/ogg'
}

/** 按扩展名推断资源 MIME；SVG 必须带 image/svg+xml 才能在 <img> 中渲染（编辑器预览等场景复用） */
export const guessMime = (path: string) => {
    const ext = path.split('.').pop()?.toLowerCase() || ''
    return mimeByExt[ext] || 'application/octet-stream'
}

const bytesToBlobUrl = (bytes: number[], path: string) => {
    const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: guessMime(path) }))
    blobUrls.add(url)
    return url
}

const readResourceUrl = async (skinId: string, path: string) => {
    if (httpUrlPattern.test(path)) return path
    const bytes = await skinApi.readResource(skinId, path)
    return bytesToBlobUrl(bytes, path)
}

const sanitizeVars = (vars?: Record<string, string>) => {
    const safe: Record<string, string> = {}
    if (!vars) return safe
    for (const [key, value] of Object.entries(vars)) {
        if (!cssVarNamePattern.test(key)) continue
        if (typeof value !== 'string' || forbiddenValuePattern.test(value)) continue
        safe[key] = value
    }
    return safe
}

const upsertStyle = (id: string, css: string) => {
    let el = document.getElementById(id) as HTMLStyleElement | null
    if (!el) {
        el = document.createElement('style')
        el.id = id
        document.head.appendChild(el)
    }
    el.textContent = css
}

const removeStyle = (id: string) => {
    document.getElementById(id)?.remove()
}

export const injectCSSVariables = (colors?: Record<string, string>, layout?: Record<string, string>) => {
    const merged = { ...sanitizeVars(colors), ...sanitizeVars(layout) }
    const entries = Object.entries(merged)
    if (!entries.length) {
        removeStyle(VARS_STYLE_ID)
        skinState.isDark = probeIsDark()
        return
    }
    const body = entries.map(([key, value]) => `  ${key}: ${value};`).join('\n')
    upsertStyle(VARS_STYLE_ID, `:root {\n${body}\n}`)
    skinState.isDark = probeIsDark()
}

export const loadBackgrounds = async (backgrounds: Record<string, string> | undefined, skinId: string) => {
    if (!backgrounds || !Object.keys(backgrounds).length) return
    const varLines: string[] = []
    const rules: string[] = []
    for (const [key, path] of Object.entries(backgrounds)) {
        if (!cssVarNamePattern.test(`--skin-bg-${key}`)) continue
        try {
            const url = await readResourceUrl(skinId, path)
            const varName = `--skin-bg-${key}`
            varLines.push(`  ${varName}: url("${url}");`)
            const selector = backgroundSelectors[key]
            if (selector) {
                const selectors = Array.isArray(selector) ? selector : [selector]
                // 目标元素多为 scoped 样式（特异度更高），必须用 !important 才能保证皮肤背景图真正可见
                for (const sel of selectors) {
                    rules.push(
                        `${sel} { background-image: var(${varName}) !important;` +
                        ' background-size: cover !important; background-position: center !important; }'
                    )
                }
                for (const child of backgroundTransparentRules[key] || []) {
                    rules.push(`${child} { background-color: transparent !important; background-image: none !important; }`)
                }
            }
        } catch (e) {
            // ignore
        }
    }
    if (varLines.length) {
        upsertStyle(BG_STYLE_ID, `:root {\n${varLines.join('\n')}\n}\n${rules.join('\n')}`)
    }
}

export const loadFonts = async (fonts: SkinFont[] | undefined, skinId: string) => {
    if (!fonts || !fonts.length) return
    for (const font of fonts) {
        if (!font?.name || !font?.file) continue
        try {
            const url = await readResourceUrl(skinId, font.file)
            const face = new FontFace(font.name, `url("${url}")`)
            await face.load()
            document.fonts.add(face)
            loadedFontFaces.push(face)
            if (font.target === 'body') {
                if (savedBodyFontFamily === null) {
                    savedBodyFontFamily = document.body.style.fontFamily
                }
                document.body.style.fontFamily = `"${font.name}", ${savedBodyFontFamily || 'sans-serif'}`
            }
        } catch (e) {
            // ignore
        }
    }
}

export const loadSounds = async (sounds: Record<string, string> | undefined, skinId: string) => {
    if (!sounds || !Object.keys(sounds).length) return
    for (const [key, path] of Object.entries(sounds)) {
        try {
            const url = await readResourceUrl(skinId, path)
            const audio = new Audio(url)
            audio.preload = 'auto'
            soundRegistry.set(key, audio)
        } catch (e) {
            // ignore
        }
    }
}

export const playSkinSound = (key: string) => {
    const audio = soundRegistry.get(key)
    if (!audio) return
    audio.currentTime = 0
    audio.play().catch(() => {})
}

export const loadIcons = async (icons: Record<string, string> | undefined, skinId: string) => {
    if (!icons || !Object.keys(icons).length) return
    for (const [name, path] of Object.entries(icons)) {
        try {
            iconRegistry[name] = await readResourceUrl(skinId, path)
        } catch (e) {
            // ignore
        }
    }
}

export const getSkinIconUrl = (name: string) => iconRegistry[name] || ''

export const loadImages = async (images: Record<string, string> | undefined, skinId: string) => {
    if (!images || !Object.keys(images).length) return
    for (const [name, path] of Object.entries(images)) {
        try {
            imageRegistry[name] = await readResourceUrl(skinId, path)
        } catch (e) {
            // ignore
        }
    }
}

export const getSkinImageUrl = (name: string) => imageRegistry[name] || ''

export const setSkinTexts = (texts?: Record<string, string>) => {
    Object.keys(skinTexts).forEach((key) => delete skinTexts[key])
    if (!texts) return
    for (const key of TEXT_KEYS) {
        const value = texts[key]
        if (typeof value === 'string' && value.trim()) skinTexts[key] = value.trim()
    }
}

/** 平铺文字水印：单枚水印转成 SVG data-url 平铺背景，挂在最上层但不拦截交互 */
const buildWatermarkBackground = (text: string) => {
    const escaped = text
        .replace(/&/g, '&amp;')
        .replace(/</g, '&lt;')
        .replace(/>/g, '&gt;')
        .replace(/"/g, '&quot;')
        .replace(/'/g, '&apos;')
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="260" height="170"><text x="130" y="85" transform="rotate(-18 130 85)" text-anchor="middle" dominant-baseline="middle" font-size="15" font-family="'Microsoft YaHei', 'PingFang SC', sans-serif" fill="rgba(128,128,138,0.9)" fill-opacity="0.14">${escaped}</text></svg>`
    return `url("data:image/svg+xml,${encodeURIComponent(svg)}")`
}

export const applyWatermark = (text?: string) => {
    document.getElementById(WATERMARK_ID)?.remove()
    if (!text) return
    const el = document.createElement('div')
    el.id = WATERMARK_ID
    el.style.cssText =
        'position:fixed;inset:0;z-index:2600;pointer-events:none;background-repeat:repeat;' +
        `background-image:${buildWatermarkBackground(text)};`
    document.body.appendChild(el)
}

export const clearSkin = () => {
    removeStyle(VARS_STYLE_ID)
    removeStyle(BG_STYLE_ID)
    document.getElementById(WATERMARK_ID)?.remove()
    skinState.isDark = probeIsDark()
    loadedFontFaces.forEach((face) => {
        try {
            document.fonts.delete(face)
        } catch (e) {
            // ignore
        }
    })
    loadedFontFaces.length = 0
    if (savedBodyFontFamily !== null) {
        document.body.style.fontFamily = savedBodyFontFamily
        savedBodyFontFamily = null
    }
    soundRegistry.clear()
    Object.keys(iconRegistry).forEach((key) => delete iconRegistry[key])
    Object.keys(imageRegistry).forEach((key) => delete imageRegistry[key])
    Object.keys(skinTexts).forEach((key) => delete skinTexts[key])
    blobUrls.forEach((url) => URL.revokeObjectURL(url))
    blobUrls.clear()
}

export const applySkin = async (skinData: SkinData) => {
    clearSkin()
    const { info, skinJson } = skinData
    injectCSSVariables(skinJson.colors, skinJson.layout)
    setSkinTexts(skinJson.texts)
    applyWatermark(skinTexts.watermark)
    const resources = skinJson.resources
    if (!resources) return
    await Promise.all([
        loadBackgrounds(resources.backgrounds, info.id),
        loadFonts(resources.fonts, info.id),
        loadSounds(resources.sounds, info.id),
        loadIcons(resources.icons, info.id),
        loadImages(resources.images, info.id)
    ])
}
