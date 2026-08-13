import { reactive } from 'vue'
import skinApi from '@/api/moudels/skin'
import type { SkinData, SkinFont } from '@/api/moudels/skin'

const VARS_STYLE_ID = 'skin-vars'
const BG_STYLE_ID = 'skin-backgrounds'

const backgroundSelectors: Record<string, string> = {
    app: '#app',
    chat: '.conversation-area',
    sidebar: '.chat-left',
    titlebar: '.title-bar',
    input: '.chat-input-container'
}

const forbiddenValuePattern = /url\s*\(|@import|expression\s*\(|javascript\s*:/i
const cssVarNamePattern = /^--[a-zA-Z][\w-]*$/
const httpUrlPattern = /^https?:\/\//i

const blobUrls = new Set<string>()
const loadedFontFaces: FontFace[] = []
const soundRegistry = new Map<string, HTMLAudioElement>()
const iconRegistry = reactive<Record<string, string>>({})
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

const guessMime = (path: string) => {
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
                rules.push(`${selector} { background-image: var(${varName}); background-size: cover; background-position: center; }`)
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

export const clearSkin = () => {
    removeStyle(VARS_STYLE_ID)
    removeStyle(BG_STYLE_ID)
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
    blobUrls.forEach((url) => URL.revokeObjectURL(url))
    blobUrls.clear()
}

export const applySkin = async (skinData: SkinData) => {
    clearSkin()
    const { info, skinJson } = skinData
    injectCSSVariables(skinJson.colors, skinJson.layout)
    const resources = skinJson.resources
    if (!resources) return
    await Promise.all([
        loadBackgrounds(resources.backgrounds, info.id),
        loadFonts(resources.fonts, info.id),
        loadSounds(resources.sounds, info.id),
        loadIcons(resources.icons, info.id)
    ])
}
