import { PALETTES, normalizePaletteName, type MermaidPaletteName } from './palettes'

/** 宿主主题 token：由调用方从应用 CSS 变量/实际 DOM 背景解析后传入。 */
export interface HostThemeTokens {
    /** 图表所在的真实底色（用于连线标签底色、深色模式填色混合） */
    background?: string
    secondary?: string
    foreground?: string
    mutedForeground?: string
    border?: string
    accent?: string
    fontFamily?: string
    fontSize?: string
    /** 非流程图的系列色（cScale / pie / git 等） */
    series?: string[]
}

/** token 未提供时的兜底值。不是应用实时主题，仅用于独立调用场景。 */
export const HOST_DEFAULTS: Record<'dark' | 'light', HostThemeTokens> = {
    dark: {
        background: '#181818',
        secondary: '#303030',
        foreground: '#ffffff',
        mutedForeground: '#999999',
        border: 'rgba(255,255,255,0.082)'
    },
    light: {
        background: '#ffffff',
        secondary: '#f3f3f3',
        foreground: '#1a1c1f',
        mutedForeground: '#818285',
        border: 'rgba(26,28,31,0.08)'
    }
}

export type MermaidThemeVariables = Record<string, any>

export interface CreateThemeVariablesOptions {
    palette?: MermaidPaletteName | 'default'
    dark?: boolean
    tokens?: HostThemeTokens
    overrides?: Record<string, unknown>
    /** 解析 CSS 变量时读取的作用域元素，默认 document.body */
    scope?: HTMLElement
}

/**
 * 把任意 CSS 颜色（含 var() / rgba / color-mix）规范化为 canvas 可读的 rgb(a) 字符串。
 * 之所以绕一层 canvas，是因为 SVG 与 canvas 对颜色写法（尤其 alpha）的接受度不同。
 */
function normalizeColor(value: string, scope: HTMLElement): string {
    const probe = document.createElement('span')
    probe.style.cssText = 'display:none'
    probe.style.color = value
    scope.append(probe)
    try {
        const computed = getComputedStyle(probe).color
        const canvas = document.createElement('canvas')
        canvas.width = canvas.height = 1
        const context = canvas.getContext('2d', { willReadFrequently: true })
        if (!context) return computed
        context.fillStyle = computed
        context.fillRect(0, 0, 1, 1)
        const [r, g, b, a] = context.getImageData(0, 0, 1, 1).data
        return a === 255
            ? `#${[r, g, b].map((v) => v.toString(16).padStart(2, '0')).join('')}`
            : `rgba(${r}, ${g}, ${b}, ${(a / 255).toFixed(4)})`
    } finally {
        probe.remove()
    }
}

/** 把宿主状态映射为 Mermaid 主题变量（保留 Codex 客户端的字段映射关系）。 */
export function createThemeVariables(options: CreateThemeVariablesOptions = {}): MermaidThemeVariables {
    const paletteName = normalizePaletteName(options.palette)
    const dark = options.dark ?? true
    const scope = options.scope ?? document.body
    const color = PALETTES[paletteName][dark ? 'dark' : 'light']
    const host = { ...HOST_DEFAULTS[dark ? 'dark' : 'light'], ...options.tokens }
    const resolve = (value: string) => normalizeColor(value, scope)
    const css = (name: string, fallback: string) => resolve(`var(${name}, ${fallback})`)
    const surface = resolve(host.background ?? HOST_DEFAULTS[dark ? 'dark' : 'light'].background!)
    const secondary = resolve(
        host.secondary ?? HOST_DEFAULTS[dark ? 'dark' : 'light'].secondary!
    )
    const text = resolve(host.foreground ?? HOST_DEFAULTS[dark ? 'dark' : 'light'].foreground!)
    const muted = resolve(
        host.mutedForeground ?? HOST_DEFAULTS[dark ? 'dark' : 'light'].mutedForeground!
    )
    const border = resolve(host.border ?? HOST_DEFAULTS[dark ? 'dark' : 'light'].border!)
    const accent = resolve(host.accent ?? color.text)
    const primary = css(
        '--mermaid-node-color',
        `color-mix(in srgb, ${accent} ${dark ? 30 : 18}%, ${surface})`
    )
    const primaryBorder = css('--mermaid-node-border-color', accent)
    const series = Array.from({ length: 12 }, (_, i) =>
        css(
            `--mermaid-chart-color-${i + 1}`,
            host.series?.[i % (host.series?.length || 1)] ?? accent
        )
    )
    const secondSeries = series[1] ?? accent
    return {
        fontFamily:
            host.fontFamily ?? '-apple-system, system-ui, "Segoe UI", "PingFang SC", sans-serif',
        fontSize: host.fontSize ?? '14px',
        background: 'transparent',
        surfaceColor: surface,
        primaryColor: primary,
        primaryTextColor: text,
        primaryBorderColor: primaryBorder,
        secondaryColor: secondary,
        secondaryTextColor: text,
        secondaryBorderColor: secondSeries,
        tertiaryColor: secondary,
        tertiaryTextColor: text,
        tertiaryBorderColor: border,
        textColor: text,
        titleColor: text,
        lineColor: muted,
        arrowheadColor: muted,
        mainBkg: primary,
        nodeBkg: primary,
        nodeBorder: primaryBorder,
        nodeTextColor: text,
        clusterBkg: secondary,
        clusterBorder: border,
        edgeLabelBackground: surface,
        flowchartNodeColor: css('--mermaid-node-color', color.node),
        flowchartNodeBorderColor: css(
            '--mermaid-node-border-color',
            dark ? 'rgba(255,255,255,0.1)' : 'rgba(0,0,0,0.1)'
        ),
        flowchartTextColor: color.text,
        flowchartDecisionColor: color.decision,
        flowchartLineColor: css('--mermaid-node-border-color', color.line),
        flowchartEdgeLabelColor: color.label ?? color.decision,
        flowchartEdgeLabelBorderColor: css(
            '--mermaid-node-border-color',
            color.labelBorder ?? color.line
        ),
        actorBkg: primary,
        actorBorder: primaryBorder,
        actorTextColor: text,
        actorLineColor: muted,
        signalColor: muted,
        signalTextColor: text,
        labelBoxBkgColor: surface,
        labelBoxBorderColor: border,
        labelTextColor: text,
        loopTextColor: text,
        noteBkgColor: secondary,
        noteBorderColor: secondSeries,
        noteTextColor: text,
        sectionBkgColor: secondary,
        sectionBkgColor2: primary,
        taskBkgColor: primary,
        taskBorderColor: primaryBorder,
        activeTaskBkgColor: primary,
        activeTaskBorderColor: primaryBorder,
        doneTaskBkgColor: secondary,
        doneTaskBorderColor: border,
        critBkgColor: secondary,
        critBorderColor: secondSeries,
        taskTextColor: text,
        taskTextOutsideColor: text,
        pieTitleTextColor: text,
        pieSectionTextColor: text,
        pieLegendTextColor: text,
        pieStrokeColor: surface,
        pieStrokeWidth: '2px',
        pieOuterStrokeColor: surface,
        pieOuterStrokeWidth: '2px',
        quadrant1TextFill: text,
        quadrant2TextFill: text,
        quadrant3TextFill: text,
        quadrant4TextFill: text,
        quadrantPointTextFill: text,
        quadrantXAxisTextFill: text,
        quadrantYAxisTextFill: text,
        quadrantTitleFill: text,
        ...Object.fromEntries(series.map((value, i) => [`cScale${i}`, value])),
        ...Object.fromEntries(series.slice(0, 8).map((value, i) => [`fillType${i}`, value])),
        ...Object.fromEntries(series.map((value, i) => [`pie${i + 1}`, value])),
        ...Object.fromEntries(series.slice(0, 8).map((value, i) => [`git${i}`, value])),
        ...(options.overrides ?? {})
    }
}