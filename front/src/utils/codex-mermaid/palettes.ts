/**
 * 流程图配色常量。
 *
 * 从 Codex 客户端（26.1016.61520）打包文件提取的 7 套明暗配色，作为
 * 「节点填充 / 判断节点填充 / 文字 / 连线」的基色。移植来源与限制说明见
 * `docs/mermaid-rendering.md`。
 */
export interface MermaidPalette {
    /** 普通节点填充色 */
    node: string
    /** 判断节点（菱形转圆角矩形）填充色 */
    decision: string
    /** 节点文字颜色 */
    text: string
    /** 连线颜色 */
    line: string
    /** 连线标签填充色（缺省时由主题的 edgeLabelBackground 提供） */
    label?: string
    /** 连线标签边框色（缺省时由主题的 nodeBorder 提供） */
    labelBorder?: string
}

export type MermaidPaletteName =
    | 'blue'
    | 'green'
    | 'yellow'
    | 'pink'
    | 'orange'
    | 'purple'
    | 'black'

export interface MermaidPalettePair {
    light: MermaidPalette
    dark: MermaidPalette
}

export const PALETTES: Record<MermaidPaletteName, MermaidPalettePair> = {
    blue: {
        light: { node: '#e5f3ff', decision: '#f5faff', text: '#004f99', line: '#cedbe5' },
        dark: { node: '#00284d', decision: '#000e1a', text: '#99ceff', line: '#1a3e5f' }
    },
    green: {
        light: {
            node: '#d9f4e4',
            decision: '#edfaf2',
            text: '#00692a',
            line: '#c3dccd',
            labelBorder: '#a6d3b8'
        },
        dark: { node: '#003716', decision: '#021c0c', text: '#8cdfad', line: '#1a4b2d' }
    },
    yellow: {
        light: { node: '#fff6d9', decision: '#fffbed', text: '#6e5400', line: '#e5ddc3' },
        dark: { node: '#4d3b00', decision: '#271d00', text: '#ffe48c', line: '#5f4f1a' }
    },
    pink: {
        light: { node: '#ffe8f3', decision: '#fff4f9', text: '#963c67', line: '#e5d1db' },
        dark: { node: '#4d1f34', decision: '#29101c', text: '#ffbada', line: '#5f3548' }
    },
    orange: {
        light: { node: '#ffe7d9', decision: '#fff5f0', text: '#6d2e0f', line: '#e5d0c3' },
        dark: { node: '#4a2206', decision: '#281105', text: '#ffb790', line: '#5c381f' }
    },
    purple: {
        light: { node: '#efe5fe', decision: '#f9f5fe', text: '#6b3ab4', line: '#d7cee5' },
        dark: { node: '#2c184a', decision: '#170c26', text: '#ceb0fb', line: '#412f5c' }
    },
    black: {
        light: {
            node: '#f3f3f3',
            decision: '#f9f9f9',
            text: '#414141',
            line: '#dbdbdb',
            label: '#fcfcfc'
        },
        dark: { node: '#181818', decision: '#131313', text: '#e8e8e8', line: '#2f2f2f' }
    }
}

/** `default` 是客户端对蓝色配色的别名。 */
export const normalizePaletteName = (
    name: string | undefined,
    fallback: MermaidPaletteName = 'blue'
): MermaidPaletteName => {
    if (!name) return fallback
    if (name === 'default') return 'blue'
    return name in PALETTES ? (name as MermaidPaletteName) : fallback
}