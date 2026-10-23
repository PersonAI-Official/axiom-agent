import mermaid from 'mermaid'
import type { LayoutLoaderDefinition } from 'mermaid'
import { LAYOUT_NAME, registerCodexLayout } from './layout'
import { createThemeCSS } from './styles'
import {
    createThemeVariables,
    type CreateThemeVariablesOptions,
    type MermaidThemeVariables
} from './theme'

export { PALETTES, normalizePaletteName } from './palettes'
export type { MermaidPaletteName, MermaidPalette } from './palettes'
export { createThemeCSS } from './styles'
export { createThemeVariables, HOST_DEFAULTS } from './theme'
export type { CreateThemeVariablesOptions, HostThemeTokens } from './theme'
export { createCodexLayout, registerCodexLayout, LAYOUT_NAME } from './layout'

/** 所有图表类型统一关闭 useMaxWidth：由外层容器决定缩放，避免 SVG 自带 max-width 抖动。 */
const DIAGRAM_TYPES = [
    'flowchart',
    'sequence',
    'gantt',
    'journey',
    'class',
    'state',
    'er',
    'pie',
    'quadrantChart',
    'xyChart',
    'requirement',
    'mindmap',
    'kanban',
    'timeline',
    'gitGraph',
    'c4',
    'sankey',
    'block',
    'packet',
    'architecture',
    'radar'
] as const

export function createMermaidConfig(
    theme: MermaidThemeVariables,
    { dark = true, flowchart = true }: { dark?: boolean; flowchart?: boolean } = {}
): Record<string, any> {
    return {
        startOnLoad: false,
        securityLevel: 'strict',
        suppressErrorRendering: true,
        theme: 'base',
        themeVariables: theme,
        layout: flowchart ? LAYOUT_NAME : 'elk',
        ...(flowchart ? { themeCSS: createThemeCSS(theme) } : {}),
        darkMode: dark,
        fontFamily: theme.fontFamily,
        htmlLabels: false,
        ...Object.fromEntries(DIAGRAM_TYPES.map((type) => [type, { useMaxWidth: false }]))
    }
}

/**
 * 保留客户端对 Mermaid 指令的处理方式：丢弃 `%%{init}%%`（仅放行受限的
 * sequenceNumberColor）与 `click` 语句；严格模式下额外拒绝 YAML frontmatter，
 * 避免图内配置悄悄覆盖主题与布局。
 */
export function normalizeSource(source: string, strictConfig = true): string {
    if (strictConfig && /^\s*---(?:\r?\n|$)/.test(source)) {
        throw new Error('图表源码包含 YAML frontmatter，请移除后改为在主题中配置样式。')
    }
    return source
        .replace(/%%\{[\s\S]*?\}%%/g, (directive) => {
            if (/["']?securityLevel["']?\s*:/i.test(directive)) {
                throw new Error('图表源码不允许覆盖 securityLevel。')
            }
            const match = directive.match(/^%%\{\s*(?:init|initialize)\s*:\s*(\{[\s\S]*\})\s*\}%%$/i)
            if (match) {
                try {
                    const config = JSON.parse(match[1].replace(/'/g, '"'))
                    const theme = config.themeVariables
                    if (
                        Object.keys(config).every((key) => ['theme', 'themeVariables'].includes(key)) &&
                        (config.theme === undefined || config.theme === 'base') &&
                        theme &&
                        Object.keys(theme).every((key) => key === 'sequenceNumberColor') &&
                        /^#(?:[a-f0-9]{3}|(?:[a-f0-9]{2}){2,4})$/i.test(theme.sequenceNumberColor)
                    ) {
                        return `%%{init: ${JSON.stringify({ theme: 'base', themeVariables: theme })}}%%`
                    }
                } catch {
                    /* 客户端同样丢弃不支持的 init 指令 */
                }
            }
            return ''
        })
        .replace(/^\s*click\s+.*$/gim, '')
        .trim()
}

/** 判断是否为流程图/图（只有这两类走自定义 ELK 布局与 Codex 节点样式）。 */
export function isFlowchartSource(source: string): boolean {
    const firstLine = source
        .split(/\r?\n/)
        .find((line) => line.trim() && !line.trim().startsWith('%%'))
    return /^\s*(?:flowchart|graph)\b/i.test(firstLine ?? '')
}

/**
 * 深色模式下把节点显式填色与宿主底色按 22% 原色做 OKLab 混合，
 * 并把节点文字统一改成主题文字色（Agent 常用浅色 classDef，深色底上会刺眼）。
 */
function softenInlineFills(svg: string, theme: MermaidThemeVariables): string {
    const template = document.createElement('template')
    template.innerHTML = svg
    const shapes = template.content.querySelectorAll(
        '.node > .label-container[style*="fill"], .node > .label-container.outer-path > path[style*="fill"]'
    )
    for (const shape of shapes) {
        const fill = (shape as HTMLElement).style.getPropertyValue('fill')
        if (!CSS.supports('color', fill)) continue
        if (fill.trim().toLowerCase() !== 'transparent') {
            ;(shape as HTMLElement).style.setProperty(
                'fill',
                `color-mix(in oklab, ${fill} 22%, ${theme.surfaceColor})`,
                'important'
            )
        }
        for (const text of shape.closest('.node')?.querySelectorAll('text, tspan') ?? []) {
            ;(text as HTMLElement).style.setProperty('fill', theme.textColor, 'important')
        }
    }
    return template.innerHTML
}

export interface RenderCodexMermaidOptions extends CreateThemeVariablesOptions {
    /** SVG id 前缀（必须是字母开头的字母/数字/_/-） */
    id?: string
    /** 拒绝 YAML frontmatter，默认开启 */
    strictConfig?: boolean
}

let queue: Promise<unknown> = Promise.resolve()

/**
 * 浏览器端渲染入口。Mermaid 使用全局配置，因此所有调用串行执行。
 * 返回 SVG 字符串（透明背景，由宿主容器提供底色）。
 */
export function renderCodexMermaid(
    source: string,
    options: RenderCodexMermaidOptions = {}
): Promise<string> {
    const task = queue.then(async () => {
        if (typeof document === 'undefined') {
            throw new Error('renderCodexMermaid requires a browser DOM.')
        }
        const { strictConfig = true, dark = true } = options
        const id =
            options.id ??
            `codex-mermaid-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`
        if (!/^[a-zA-Z][\w-]*$/.test(id)) {
            throw new Error('SVG id 必须以字母开头，且只包含字母、数字、_ 或 -。')
        }
        const code = normalizeSource(source, strictConfig)
        if (!code) throw new Error('图表源码为空。')
        registerCodexLayout(mermaid as unknown as Parameters<typeof registerCodexLayout>[0])
        const theme = createThemeVariables(options)
        mermaid.initialize(createMermaidConfig(theme, { dark, flowchart: isFlowchartSource(code) }))
        if (document.fonts?.ready) await document.fonts.ready
        const staging = document.createElement('div')
        staging.style.cssText =
            'position:fixed;left:-100000px;top:0;visibility:hidden;pointer-events:none'
        document.body.append(staging)
        try {
            const { svg } = await mermaid.render(id, code, staging)
            return dark ? softenInlineFills(svg, theme) : svg
        } finally {
            staging.remove()
        }
    })
    queue = task.then(
        () => undefined,
        () => undefined
    )
    return task
}

/** 供预览/调试使用：当前注册的布局名 */
export const CODEX_LAYOUT_NAME: string = LAYOUT_NAME
export type { LayoutLoaderDefinition }