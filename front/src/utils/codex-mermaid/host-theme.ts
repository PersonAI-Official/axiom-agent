import { normalizePaletteName, type MermaidPaletteName } from './palettes'
import type { HostThemeTokens } from './theme'

export interface MermaidHostTheme {
    dark: boolean
    palette: MermaidPaletteName
    tokens: HostThemeTokens
}

type HostThemeListener = () => void

const hostThemeListeners = new Set<HostThemeListener>()
let hostThemeObserver: MutationObserver | null = null

const notifyHostThemeListeners = () => {
    for (const listener of hostThemeListeners) listener()
}

/**
 * 订阅宿主主题变化（皮肤切换会替换 `<style id="skin-vars">`、切换根节点 class、
 * 或改写 body 字体），用于让已渲染的图表按新主题重绘。
 * 桌面端皮肤切换只改 CSS 变量，不会触发组件 props 更新，因此需要监听 DOM。
 * 同一时刻只保留一个观察者；回调可能连续触发，订阅方应自行 debounce。
 */
export function subscribeHostTheme(listener: HostThemeListener): () => void {
    hostThemeListeners.add(listener)
    if (!hostThemeObserver && typeof MutationObserver !== 'undefined') {
        hostThemeObserver = new MutationObserver(notifyHostThemeListeners)
        hostThemeObserver.observe(document.documentElement, {
            attributes: true,
            attributeFilter: ['style', 'class', 'data-theme']
        })
        hostThemeObserver.observe(document.body, {
            attributes: true,
            attributeFilter: ['style', 'class']
        })
        hostThemeObserver.observe(document.head, {
            childList: true,
            subtree: true,
            characterData: true
        })
    }
    return () => {
        hostThemeListeners.delete(listener)
        if (hostThemeListeners.size === 0) {
            hostThemeObserver?.disconnect()
            hostThemeObserver = null
        }
    }
}

interface Rgba {
    r: number
    g: number
    b: number
    a: number
}

const clamp01 = (value: number) => Math.min(1, Math.max(0, value))

/** 借助 canvas 把任意 CSS 颜色（含 rgba/var 已解析值）解析成数值分量。 */
function parseColor(value: string | undefined): Rgba | null {
    if (!value) return null
    const probe = document.createElement('span')
    probe.style.cssText = 'display:none'
    probe.style.color = value
    document.body.append(probe)
    try {
        const computed = getComputedStyle(probe).color
        const canvas = document.createElement('canvas')
        canvas.width = canvas.height = 1
        const context = canvas.getContext('2d', { willReadFrequently: true })
        if (!context) return null
        context.fillStyle = computed
        context.fillRect(0, 0, 1, 1)
        const [r, g, b, a] = context.getImageData(0, 0, 1, 1).data
        return { r, g, b, a: a / 255 }
    } catch {
        return null
    } finally {
        probe.remove()
    }
}

const toHex = ({ r, g, b }: Rgba) =>
    `#${[r, g, b].map((v) => Math.round(v).toString(16).padStart(2, '0')).join('')}`

/** 把 `top` 叠在 `bottom` 之上（alpha 合成），用于确定图表真实底色。 */
function composite(top: Rgba, bottom: Rgba): Rgba {
    const a = top.a + bottom.a * (1 - top.a)
    if (a === 0) return { r: 0, g: 0, b: 0, a: 0 }
    const blend = (t: number, b: number) => (t * top.a + b * bottom.a * (1 - top.a)) / a
    return {
        r: blend(top.r, bottom.r),
        g: blend(top.g, bottom.g),
        b: blend(top.b, bottom.b),
        a
    }
}

/** 以 `base` 为底，把 `tint` 按比例混入，返回不透明 hex。 */
function mixColor(base: Rgba, tint: Rgba, tintRatio: number): string {
    const ratio = clamp01(tintRatio)
    return toHex({
        r: base.r + (tint.r - base.r) * ratio,
        g: base.g + (tint.g - base.g) * ratio,
        b: base.b + (tint.b - base.b) * ratio,
        a: 1
    })
}

/**
 * 沿 DOM 祖先链自下而上合成背景色，得到图表实际呈现的底色。
 * 聊天气泡/皮肤背景图常常是半透明叠加，只取最近一层会偏色。
 */
export function resolveSurfaceColor(
    root: HTMLElement | null,
    dark = false
): string {
    const layers: Rgba[] = []
    let element: HTMLElement | null = root ?? document.body
    while (element) {
        const parsed = parseColor(getComputedStyle(element).backgroundColor)
        if (parsed && parsed.a > 0.001) {
            layers.push(parsed)
            if (parsed.a >= 0.999) break
        }
        element = element.parentElement
    }
    // 自底向上叠加：先取最外层（祖先），再逐层把子层压上去
    let base: Rgba = layers.length
        ? layers[layers.length - 1]
        : { r: dark ? 24 : 255, g: dark ? 24 : 255, b: dark ? 24 : 255, a: 1 }
    for (let i = layers.length - 2; i >= 0; i -= 1) {
        base = composite(layers[i], base)
    }
    if (base.a < 0.999) {
        const fallback: Rgba = { r: dark ? 24 : 255, g: dark ? 24 : 255, b: dark ? 24 : 255, a: 1 }
        base = composite(base, fallback)
    }
    return toHex(base)
}

/** 由强调色色相挑选最接近的 Codex 配色；低饱和（灰阶皮肤）用 black。 */
function pickPaletteByAccent(accent: string | undefined): MermaidPaletteName {
    const rgb = parseColor(accent)
    if (!rgb) return 'blue'
    const r = rgb.r / 255
    const g = rgb.g / 255
    const b = rgb.b / 255
    const max = Math.max(r, g, b)
    const min = Math.min(r, g, b)
    const delta = max - min
    const lightness = (max + min) / 2
    const saturation = delta === 0 ? 0 : delta / (1 - Math.abs(2 * lightness - 1))
    if (saturation < 0.15) return 'black'
    let hue = 0
    if (delta !== 0) {
        if (max === r) hue = ((g - b) / delta) % 6
        else if (max === g) hue = (b - r) / delta + 2
        else hue = (r - g) / delta + 4
        hue *= 60
        if (hue < 0) hue += 360
    }
    if (hue < 15 || hue >= 345) return 'orange'
    if (hue < 45) return 'orange'
    if (hue < 75) return 'yellow'
    if (hue < 165) return 'green'
    if (hue < 255) return 'blue'
    if (hue < 300) return 'purple'
    return 'pink'
}

/**
 * 读取应用实时主题，产出 Codex Mermaid 所需的宿主 token。
 * `root` 应是图表编辑器的容器（用于取继承字体、真实底色与最近的皮肤变量）。
 */
export function readHostTheme(root: HTMLElement | null, dark: boolean): MermaidHostTheme {
    const element = root ?? document.body
    const computed = getComputedStyle(element)
    const surface = parseColor(resolveSurfaceColor(element, dark)) ?? {
        r: dark ? 24 : 255,
        g: dark ? 24 : 255,
        b: dark ? 24 : 255,
        a: 1
    }
    const text = parseColor(computed.color) ?? {
        r: dark ? 255 : 26,
        g: dark ? 255 : 28,
        b: dark ? 255 : 31,
        a: 1
    }
    const accentColor =
        getComputedStyle(document.documentElement).getPropertyValue('--app-accent').trim() ||
        computed.color
    const paletteOverride = getComputedStyle(document.documentElement)
        .getPropertyValue('--mermaid-diagram-palette')
        .trim()
    const palette = paletteOverride
        ? normalizePaletteName(paletteOverride)
        : pickPaletteByAccent(accentColor)
    return {
        dark,
        palette,
        tokens: {
            background: toHex(surface),
            secondary: mixColor(surface, text, 0.06),
            foreground: toHex(text),
            mutedForeground: mixColor(surface, text, 0.55),
            border: mixColor(surface, text, 0.14),
            accent: accentColor || undefined,
            fontFamily: computed.fontFamily
        }
    }
}