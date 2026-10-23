<script setup lang="ts">
// 对话内 Mermaid 图表：Codex ELK 布局 + 宿主主题适配 + 流式骨架 / 错误兜底 + 工具栏。
// 由 x-markdown-vue 的 codeXRender 调用，替换内置 SyntaxMermaid。
import {
    Check,
    Code2,
    Copy,
    Download,
    Maximize2,
    Minimize2,
    TriangleAlert,
    ZoomIn,
    ZoomOut
} from 'lucide-vue-next'
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { readChartCache, writeChartCache, type CachedChart } from '@/utils/codex-mermaid/chart-cache'
import {
    getLoadedMermaidCore,
    loadMermaidCore,
    type MermaidCore
} from '@/utils/codex-mermaid/core-loader'
import { releaseSvgId, withUniqueSvgId } from '@/utils/codex-mermaid/svg-ids'

// x-markdown 会把代码块组件的全部 props 一并传进来，未声明的会落到根 DOM，必须关闭透传。
defineOptions({ inheritAttrs: false })

const props = defineProps<{
    raw?: { content?: string; inline?: boolean; language?: string }
    isDark?: boolean
    enableAnimate?: boolean
}>()

// 流式内容停止变化后延迟渲染，避免每个 chunk 都跑一次 ELK 布局。
const STREAM_RENDER_DELAY = 450
// 皮肤切换会连续触发多次 DOM 变更，合并成一次重渲染。
const THEME_RENDER_DELAY = 200
const COPY_FEEDBACK_DELAY = 1600
const ZOOM_FACTOR = 1.25
const ZOOM_MIN = 0.25
const ZOOM_MAX = 4

const rootEl = ref<HTMLElement | null>(null)
const viewportEl = ref<HTMLElement | null>(null)

const source = computed(() => (props.raw?.content ?? '').replace(/\r\n/g, '\n').trim())
const isEmpty = computed(() => !source.value)

const status = ref<'idle' | 'loading' | 'ready' | 'error'>('idle')
const svgHtml = shallowRef('')
const naturalSize = ref({ width: 0, height: 0 })
const errorMessage = ref('')
const surfaceColor = ref('')
const viewportWidth = ref(0)
const viewportHeight = ref(0)
const showSource = ref(false)
const copied = ref(false)
const isFullscreen = ref(false)
const autoFit = ref(true)
const zoom = ref(1)

let renderToken = 0
let appliedSource: string | null = null
let inFlightKey: string | null = null
let disposed = false
let streamTimer: number | undefined
let themeTimer: number | undefined
let copyTimer: number | undefined
let unsubscribeTheme: (() => void) | undefined
let fallbackThemeObserver: MutationObserver | undefined
let resizeObserver: ResizeObserver | undefined

const fitScale = computed(() => {
    const width = naturalSize.value.width
    const availableWidth = viewportWidth.value
    if (!width || !availableWidth) return 1
    const widthScale = availableWidth / width
    // 全屏时同时受可视区高度约束，避免扁平图表在上下留出大片空白。
    const height = naturalSize.value.height
    const availableHeight = viewportHeight.value
    const heightScale =
        isFullscreen.value && height && availableHeight ? availableHeight / height : Infinity
    return Math.min(1, Math.max(0.05, Math.min(widthScale, heightScale)))
})

const effectiveScale = computed(() => (autoFit.value ? fitScale.value : zoom.value))
const displayPercent = computed(() => Math.max(1, Math.round(effectiveScale.value * 100)))
const canZoomIn = computed(() => status.value === 'ready' && effectiveScale.value < ZOOM_MAX - 0.001)
const canZoomOut = computed(
    () => status.value === 'ready' && effectiveScale.value > ZOOM_MIN + 0.001
)

const svgStyle = computed(() => {
    const width = naturalSize.value.width
    if (!width) return undefined
    return { width: `${Math.max(1, Math.round(width * effectiveScale.value))}px` }
})

const rootStyle = computed(() =>
    surfaceColor.value ? { '--mermaid-surface': surfaceColor.value } : undefined
)

const cacheKey = (content: string, theme: { dark: boolean; palette: any; tokens: Record<string, any> }): string => {
    const tokens = theme.tokens ?? {}
    return JSON.stringify([
        content,
        theme.dark ? 'dark' : 'light',
        theme.palette,
        tokens.background,
        tokens.secondary,
        tokens.foreground,
        tokens.mutedForeground,
        tokens.border,
        tokens.accent,
        tokens.fontFamily
    ])
}

const normalizeError = (error: unknown): string => {
    const message = error instanceof Error ? error.message : String(error ?? '')
    const trimmed = message
        .replace(/^Error:\s*/i, '')
        // Mermaid 解析错误会附带整串期望 token 列表，对用户没有帮助，截断保留出错行。
        .replace(/\nExpecting[\s\S]*$/i, '')
        .trim()
    return trimmed || '未知的图表渲染错误'
}

const parseSvgLength = (value: string | null): number => {
    if (!value) return 0
    const text = value.trim()
    // useMaxWidth 已关闭，正常是 px；百分比宽度不可用于计算适应宽度。
    if (!text || text.endsWith('%')) return 0
    const parsed = parseFloat(text)
    return Number.isFinite(parsed) && parsed > 0 ? parsed : 0
}

/** 从 SDK 返回的 SVG 字符串解析自然宽高，用于计算「适应宽度」的初始缩放。 */
const measureSvg = (svg: string): { width: number; height: number } => {
    try {
        const documentNode = new DOMParser().parseFromString(svg, 'image/svg+xml')
        const root = documentNode.documentElement
        if (!root || root.nodeName.toLowerCase() !== 'svg') return { width: 0, height: 0 }
        const viewBox = (root.getAttribute('viewBox') ?? '').trim().split(/[\s,]+/).map(Number)
        const viewWidth = viewBox.length === 4 && Number.isFinite(viewBox[2]) ? viewBox[2] : 0
        const viewHeight = viewBox.length === 4 && Number.isFinite(viewBox[3]) ? viewBox[3] : 0
        return {
            width: parseSvgLength(root.getAttribute('width')) || viewWidth,
            height: parseSvgLength(root.getAttribute('height')) || viewHeight
        }
    } catch {
        return { width: 0, height: 0 }
    }
}

const measureViewport = () => {
    const element = viewportEl.value
    if (!element) return
    const styles = getComputedStyle(element)
    const box = element.getBoundingClientRect()
    const width = box.width - parseFloat(styles.paddingLeft) - parseFloat(styles.paddingRight)
    const height = box.height - parseFloat(styles.paddingTop) - parseFloat(styles.paddingBottom)
    if (width > 0) viewportWidth.value = width
    if (height > 0) viewportHeight.value = height
}

const showLoading = () => {
    status.value = 'loading'
    svgHtml.value = ''
    naturalSize.value = { width: 0, height: 0 }
    errorMessage.value = ''
    surfaceColor.value = ''
}

const applyChart = (entry: CachedChart, content: string) => {
    const html = withUniqueSvgId(entry.svg)
    svgHtml.value = html
    // SVG 已 patch 进 DOM，释放 id 预留（同一 tick 的并行挂载靠预留避免 id 重复）。
    void nextTick(() => releaseSvgId(html))
    naturalSize.value = { width: entry.width, height: entry.height }
    surfaceColor.value = entry.surface
    errorMessage.value = ''
    status.value = 'ready'
    if (content !== appliedSource) {
        appliedSource = content
        nextTick(() => {
            if (!viewportEl.value) return
            viewportEl.value.scrollLeft = 0
            viewportEl.value.scrollTop = 0
        })
    }
    measureViewport()
}

const failRender = (error: unknown) => {
    // 流式过程中源码通常尚不完整，报错属于预期噪声：静默停留在骨架。
    if (props.enableAnimate) {
        showLoading()
        return
    }
    status.value = 'error'
    svgHtml.value = ''
    naturalSize.value = { width: 0, height: 0 }
    surfaceColor.value = ''
    errorMessage.value = normalizeError(error)
}

const renderNow = async ({ keepVisible = false }: { keepVisible?: boolean } = {}) => {
    const content = source.value
    if (!content || disposed) return

    if (!keepVisible) showLoading()

    // 模块已就绪时先同步查缓存，命中则不经过骨架、不进入渲染队列。
    const loaded = getLoadedMermaidCore()
    if (loaded) {
        const theme = loaded.readHostTheme(rootEl.value, Boolean(props.isDark))
        const key = cacheKey(content, theme)
        const cached = readChartCache(key)
        if (cached) {
            applyChart(cached, content)
            return
        }
        if (inFlightKey === key) return
    }

    const token = ++renderToken
    let core: MermaidCore
    try {
        core = getLoadedMermaidCore() ?? (await loadMermaidCore())
    } catch (error) {
        if (token !== renderToken || disposed) return
        failRender(error)
        return
    }
    if (token !== renderToken || disposed) return

    const theme = core.readHostTheme(rootEl.value, Boolean(props.isDark))
    const key = cacheKey(content, theme)
    const cached = readChartCache(key)
    if (cached) {
        applyChart(cached, content)
        return
    }
    if (inFlightKey === key) return

    inFlightKey = key
    try {
        const svg = await core.renderCodexMermaid(content, {
            dark: theme.dark,
            palette: theme.palette,
            tokens: theme.tokens,
            scope: rootEl.value ?? undefined
        })
        if (token !== renderToken || disposed) return
        const size = measureSvg(svg)
        const entry: CachedChart = {
            svg,
            width: size.width,
            height: size.height,
            surface: String(theme.tokens?.background ?? '')
        }
        writeChartCache(key, entry)
        applyChart(entry, content)
    } catch (error) {
        if (token !== renderToken || disposed) return
        failRender(error)
    } finally {
        if (inFlightKey === key) inFlightKey = null
    }
}

const clearStreamTimer = () => {
    if (streamTimer !== undefined) {
        window.clearTimeout(streamTimer)
        streamTimer = undefined
    }
}

const scheduleStreamRender = () => {
    clearStreamTimer()
    streamTimer = window.setTimeout(() => {
        streamTimer = undefined
        void renderNow()
    }, STREAM_RENDER_DELAY)
}

const scheduleThemeRender = () => {
    if (disposed) return
    if (themeTimer !== undefined) window.clearTimeout(themeTimer)
    themeTimer = window.setTimeout(() => {
        themeTimer = undefined
        void renderNow({ keepVisible: status.value === 'ready' })
    }, THEME_RENDER_DELAY)
}

const setupThemeSubscription = async () => {
    let core: MermaidCore
    try {
        core = await loadMermaidCore()
    } catch {
        return
    }
    if (disposed) return
    if (typeof core.subscribeHostTheme === 'function') {
        unsubscribeTheme = core.subscribeHostTheme(scheduleThemeRender)
        return
    }
    // 兼容：核心模块若未提供订阅接口，退回本地 DOM 观察。
    if (typeof MutationObserver === 'undefined') return
    fallbackThemeObserver = new MutationObserver(scheduleThemeRender)
    fallbackThemeObserver.observe(document.documentElement, {
        attributes: true,
        attributeFilter: ['style', 'class', 'data-theme']
    })
    fallbackThemeObserver.observe(document.body, {
        attributes: true,
        attributeFilter: ['style', 'class']
    })
    fallbackThemeObserver.observe(document.head, {
        childList: true,
        subtree: true,
        characterData: true
    })
}

const setupResizeObserver = () => {
    if (typeof ResizeObserver === 'undefined') return
    resizeObserver = new ResizeObserver((entries) => {
        const rect = entries[0]?.contentRect
        if (!rect) return
        if (rect.width > 0) viewportWidth.value = rect.width
        if (rect.height > 0) viewportHeight.value = rect.height
    })
    if (viewportEl.value) resizeObserver.observe(viewportEl.value)
}

watch(
    viewportEl,
    (element) => {
        resizeObserver?.disconnect()
        if (!element) return
        resizeObserver?.observe(element)
        measureViewport()
    },
    { flush: 'post' }
)

watch(
    source,
    (next) => {
        clearStreamTimer()
        if (!next) {
            renderToken += 1
            inFlightKey = null
            status.value = 'idle'
            svgHtml.value = ''
            naturalSize.value = { width: 0, height: 0 }
            errorMessage.value = ''
            surfaceColor.value = ''
            showSource.value = false
            appliedSource = null
            return
        }
        if (props.enableAnimate) {
            showLoading()
            scheduleStreamRender()
            return
        }
        void renderNow()
    },
    { flush: 'post' }
)

watch(
    () => Boolean(props.enableAnimate),
    (animate) => {
        clearStreamTimer()
        if (!source.value) return
        if (animate) {
            showLoading()
            scheduleStreamRender()
            return
        }
        void renderNow()
    }
)

watch(
    () => Boolean(props.isDark),
    () => scheduleThemeRender()
)

const copySource = async () => {
    const text = source.value
    if (!text) return
    try {
        await navigator.clipboard.writeText(text)
    } catch {
        const textarea = document.createElement('textarea')
        textarea.value = text
        textarea.style.cssText = 'position:fixed;left:-9999px;top:0;opacity:0'
        document.body.append(textarea)
        textarea.select()
        try {
            document.execCommand('copy')
        } catch {
            /* 忽略：剪贴板不可用 */
        }
        textarea.remove()
    }
    copied.value = true
    if (copyTimer !== undefined) window.clearTimeout(copyTimer)
    copyTimer = window.setTimeout(() => {
        copyTimer = undefined
        copied.value = false
    }, COPY_FEEDBACK_DELAY)
}

const downloadSvg = () => {
    if (!svgHtml.value) return
    const blob = new Blob([svgHtml.value], { type: 'image/svg+xml;charset=utf-8' })
    const url = URL.createObjectURL(blob)
    const link = document.createElement('a')
    link.href = url
    link.download = `mermaid-${Date.now()}.svg`
    document.body.append(link)
    link.click()
    link.remove()
    window.setTimeout(() => URL.revokeObjectURL(url), 1000)
}

const zoomBy = (factor: number) => {
    const base = autoFit.value ? fitScale.value : zoom.value
    autoFit.value = false
    zoom.value = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, Math.round(base * factor * 100) / 100))
}

const zoomIn = () => zoomBy(ZOOM_FACTOR)
const zoomOut = () => zoomBy(1 / ZOOM_FACTOR)

const resetZoom = () => {
    autoFit.value = true
    zoom.value = 1
}

const toggleSource = () => {
    showSource.value = !showSource.value
}

const handleFullscreenChange = () => {
    const active = document.fullscreenElement === rootEl.value
    const wasFullscreen = isFullscreen.value
    isFullscreen.value = active
    if (active && !wasFullscreen) {
        // 进入全屏后重新按可视区宽高做适应缩放，而不是沿用窗口模式的比例。
        autoFit.value = true
        zoom.value = 1
    }
    // fullscreen 尺寸变化发生在事件之后，下一帧再补测一次。
    measureViewport()
    window.requestAnimationFrame(measureViewport)
}

const toggleFullscreen = async () => {
    const element = rootEl.value
    if (!element) return
    try {
        if (document.fullscreenElement === element) {
            await document.exitFullscreen()
        } else {
            await element.requestFullscreen()
        }
    } catch {
        /* 部分 WebView / iframe 环境不支持全屏，静默忽略 */
    }
}

onMounted(() => {
    setupResizeObserver()
    document.addEventListener('fullscreenchange', handleFullscreenChange)
    void setupThemeSubscription()
    if (!source.value) return
    if (props.enableAnimate) {
        showLoading()
        scheduleStreamRender()
        return
    }
    void renderNow()
})

onBeforeUnmount(() => {
    disposed = true
    renderToken += 1
    inFlightKey = null
    clearStreamTimer()
    if (themeTimer !== undefined) {
        window.clearTimeout(themeTimer)
        themeTimer = undefined
    }
    if (copyTimer !== undefined) {
        window.clearTimeout(copyTimer)
        copyTimer = undefined
    }
    unsubscribeTheme?.()
    unsubscribeTheme = undefined
    fallbackThemeObserver?.disconnect()
    fallbackThemeObserver = undefined
    resizeObserver?.disconnect()
    resizeObserver = undefined
    document.removeEventListener('fullscreenchange', handleFullscreenChange)
    if (document.fullscreenElement === rootEl.value) {
        void document.exitFullscreen().catch(() => undefined)
    }
})
</script>

<template>
  <div
    v-if="!isEmpty"
    ref="rootEl"
    class="mermaid-block"
    :class="{ 'is-dark': isDark, 'is-fullscreen': isFullscreen }"
    :style="rootStyle"
  >
    <div class="mermaid-toolbar">
      <button
        type="button"
        class="mermaid-tool"
        :class="{ 'is-success': copied }"
        :title="copied ? '已复制' : '复制源码'"
        :aria-label="copied ? '已复制' : '复制源码'"
        @click="copySource"
      >
        <Check v-if="copied" />
        <Copy v-else />
      </button>
      <button
        type="button"
        class="mermaid-tool"
        title="下载 SVG"
        aria-label="下载 SVG"
        :disabled="status !== 'ready'"
        @click="downloadSvg"
      >
        <Download />
      </button>
      <span class="mermaid-divider" aria-hidden="true"></span>
      <button
        type="button"
        class="mermaid-tool"
        title="缩小"
        aria-label="缩小图表"
        :disabled="!canZoomOut"
        @click="zoomOut"
      >
        <ZoomOut />
      </button>
      <button
        type="button"
        class="mermaid-tool mermaid-zoom"
        :title="`重置为适应宽度（当前 ${displayPercent}%）`"
        :aria-label="`重置为适应宽度，当前缩放 ${displayPercent}%`"
        :disabled="status !== 'ready'"
        @click="resetZoom"
      >
        {{ displayPercent }}%
      </button>
      <button
        type="button"
        class="mermaid-tool"
        title="放大"
        aria-label="放大图表"
        :disabled="!canZoomIn"
        @click="zoomIn"
      >
        <ZoomIn />
      </button>
      <span class="mermaid-divider" aria-hidden="true"></span>
      <button
        type="button"
        class="mermaid-tool"
        :class="{ 'is-active': showSource }"
        :title="showSource ? '收起源码' : '查看源码'"
        :aria-label="showSource ? '收起源码' : '查看源码'"
        :aria-expanded="showSource"
        @click="toggleSource"
      >
        <Code2 />
      </button>
      <button
        type="button"
        class="mermaid-tool"
        :title="isFullscreen ? '退出全屏' : '全屏'"
        :aria-label="isFullscreen ? '退出全屏' : '全屏'"
        @click="toggleFullscreen"
      >
        <Minimize2 v-if="isFullscreen" />
        <Maximize2 v-else />
      </button>
    </div>

    <div
      ref="viewportEl"
      class="mermaid-viewport"
      :class="`is-${status}`"
      :aria-busy="status === 'loading'"
    >
      <div
        v-if="status === 'ready'"
        class="mermaid-svg"
        :style="svgStyle"
        role="img"
        aria-label="Mermaid 图表"
        v-html="svgHtml"
      ></div>
      <div v-else-if="status === 'loading'" class="mermaid-skeleton" role="status" aria-live="polite">
        <div class="mermaid-skeleton-bars" aria-hidden="true">
          <span class="mermaid-skeleton-bar"></span>
          <span class="mermaid-skeleton-bar"></span>
          <span class="mermaid-skeleton-bar"></span>
        </div>
        <span class="mermaid-skeleton-label">图表生成中…</span>
      </div>
      <div v-else-if="status === 'error'" class="mermaid-error" role="alert">
        <TriangleAlert class="mermaid-error-icon" aria-hidden="true" />
        <div class="mermaid-error-body">
          <div class="mermaid-error-title">图表渲染失败</div>
          <div class="mermaid-error-message">{{ errorMessage }}</div>
          <div class="mermaid-error-actions">
            <button type="button" class="mermaid-text-button" @click="copySource">
              {{ copied ? '已复制' : '复制源码' }}
            </button>
            <button type="button" class="mermaid-text-button" @click="toggleSource">
              {{ showSource ? '收起源码' : '查看源码' }}
            </button>
          </div>
        </div>
      </div>
    </div>

    <pre v-if="showSource" class="mermaid-source">{{ source }}</pre>
  </div>
</template>

<style scoped lang="scss">
.mermaid-block {
    position: relative;
    display: flex;
    flex-direction: column;
    margin: 12px 0;
    border: 1px solid var(--app-border);
    border-radius: 10px;
    background: transparent;
    overflow: hidden;

    &:fullscreen {
        width: 100vw;
        height: 100vh;
        margin: 0;
        border: 0;
        border-radius: 0;
        background: var(--mermaid-surface, var(--app-bg, #ffffff));

        .mermaid-viewport {
            display: flex;
            flex: 1 1 auto;
            flex-direction: column;
            padding: 24px;
        }

        .mermaid-svg {
            margin: auto;
        }

        .mermaid-source {
            max-height: 30vh;
        }

        &::backdrop {
            background: var(--mermaid-surface, #000000);
        }
    }
}

.mermaid-toolbar {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 2px;
    min-height: 27px;
    padding: 4px 6px 0;
}

.mermaid-tool {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--app-text-secondary, #6b6b70);
    cursor: pointer;
    transition: background-color 0.15s ease, color 0.15s ease;

    :deep(svg) {
        width: 14px;
        height: 14px;
    }

    &:hover {
        color: var(--app-text);
        background: var(--app-bg-hover);
    }

    &:focus-visible {
        outline: 2px solid var(--app-accent, #007aff);
        outline-offset: 1px;
    }

    &:disabled {
        opacity: 0.35;
        cursor: default;
        background: transparent;
    }

    &.is-active {
        color: var(--app-accent, #007aff);
    }

    &.is-success {
        color: var(--app-success, #34c759);
    }
}

.mermaid-tool.mermaid-zoom {
    width: auto;
    min-width: 40px;
    padding: 0 5px;
    font-size: 11px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    letter-spacing: 0.1px;
}

.mermaid-divider {
    width: 1px;
    height: 12px;
    margin: 0 4px;
    background: var(--app-border);
}

.mermaid-viewport {
    padding: 12px;
    min-height: 72px;
    overflow: auto;
    overscroll-behavior: contain;

    &.is-loading,
    &.is-error {
        display: flex;
        flex-direction: column;
        justify-content: center;
    }
}

.mermaid-svg {
    margin: 0 auto;

    :deep(svg) {
        display: block;
        width: 100% !important;
        height: auto !important;
        max-width: none !important;
        margin: 0;
    }
}

.mermaid-skeleton {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    width: 100%;
    min-height: 72px;
    color: var(--app-text-tertiary, var(--app-text-secondary));
    font-size: 12px;
    line-height: 1.5;
}

.mermaid-skeleton-bars {
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: min(320px, 72%);
}

.mermaid-skeleton-bar {
    height: 9px;
    border-radius: 999px;
    background: linear-gradient(
        90deg,
        rgba(var(--app-text-rgb, 29, 29, 31), 0.05) 25%,
        rgba(var(--app-text-rgb, 29, 29, 31), 0.11) 37%,
        rgba(var(--app-text-rgb, 29, 29, 31), 0.05) 63%
    );
    background-size: 400% 100%;
    animation: mermaid-shimmer 1.4s ease-in-out infinite;

    &:nth-child(2) {
        width: 74%;
    }

    &:nth-child(3) {
        width: 88%;
    }
}

@keyframes mermaid-shimmer {
    0% {
        background-position: 100% 0;
    }

    100% {
        background-position: -100% 0;
    }
}

.mermaid-error {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    width: 100%;
    padding: 10px 12px;
    border-radius: 8px;
    background: rgba(var(--app-danger-rgb, 255, 59, 48), 0.06);
    color: var(--app-text-secondary);
}

.mermaid-error-icon {
    flex: 0 0 auto;
    width: 16px;
    height: 16px;
    margin-top: 1px;
    color: var(--app-danger, #ff3b30);
}

.mermaid-error-body {
    flex: 1 1 auto;
    min-width: 0;
}

.mermaid-error-title {
    font-size: 12px;
    font-weight: 600;
    line-height: 1.5;
    color: var(--app-danger, #ff3b30);
}

.mermaid-error-message {
    margin-top: 2px;
    font-size: 12px;
    line-height: 1.55;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
}

.mermaid-error-actions {
    display: flex;
    gap: 10px;
    margin-top: 6px;
}

.mermaid-text-button {
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--app-link, var(--app-accent, #007aff));
    font-size: 12px;
    line-height: 1.5;
    cursor: pointer;

    &:hover {
        text-decoration: underline;
    }

    &:focus-visible {
        outline: 2px solid var(--app-accent, #007aff);
        outline-offset: 1px;
    }
}

.mermaid-source {
    max-height: 240px;
    margin: 0;
    padding: 10px 12px;
    border-top: 1px solid var(--app-border-light);
    background: rgba(var(--app-text-rgb, 29, 29, 31), 0.035);
    color: var(--app-text-secondary);
    font-family: var(
        --app-code-font-family,
        'SFMono-Regular',
        Menlo,
        Consolas,
        monospace
    );
    font-size: 12px;
    line-height: 1.55;
    white-space: pre;
    overflow: auto;
    tab-size: 2;
}

@media (prefers-reduced-motion: reduce) {
    .mermaid-skeleton-bar {
        animation: none;
    }
}
</style>