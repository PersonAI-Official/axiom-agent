import { onBeforeUnmount, onMounted, ref, type Ref } from 'vue'

/**
 * 反馈悬浮按钮的动态收起判定（所有页面通用）。
 *
 * 页面可以登记「避让目标」（见 feedbackAvoidance.ts），用于对话输入框这类需要精确留白的区域；
 * 没有登记目标的页面则统一探测按钮完整展示区域下方是否压着页面内容（文字、控件、图片、表格等），
 * 压着内容时按钮收起为右侧边缘的窄把手，悬停/聚焦时再展开，避免遮挡任意页面的内容。
 */

/** 反馈按钮元素（收起动画只改 transform，不影响 offset 布局位置） */
const FAB_SELECTOR = '.feedback-fab'
/** 内容进入按钮外扩区域即视为拥挤，留出与按钮阴影相当的安全间距 */
const PROBE_PAD = 6
/** DOM 变化后重新探测的最小间隔（滚动、尺寸变化也走同一节流） */
const PROBE_INTERVAL = 120

/** 探测期间临时加到 .feedback-dock 上的类名，让按钮不参与命中测试 */
const PROBING_CLASS = 'is-probing'

/** 压在按钮下方时视为「页面内容」的元素：交互控件、媒体、表格与常见组件容器 */
const CONTENT_SELECTOR = [
    'input',
    'textarea',
    'select',
    'button',
    'a[href]',
    'label',
    'iframe',
    'img',
    'svg',
    'canvas',
    'video',
    'table',
    'thead',
    'tbody',
    'tr',
    'td',
    'th',
    '[contenteditable="true"]',
    '[role="button"]',
    '[role="textbox"]',
    '[role="menuitem"]',
    '[role="option"]',
    '[role="tab"]',
    '[role="switch"]',
    '.el-input',
    '.el-textarea',
    '.el-select',
    '.el-button',
    '.el-checkbox',
    '.el-radio',
    '.el-table',
    '.el-pagination',
    '.el-progress',
    '.el-tabs',
    '.el-tag',
    '.el-card',
    '.el-descriptions',
    '.el-form-item',
    '.el-drawer',
    '.el-dialog',
    '.el-message-box',
].join(',')

/** 反馈按钮自身（按钮与面板）不算页面内容 */
const WIDGET_SELECTOR = '.feedback-dock, .feedback-panel'

interface Rect {
    left: number
    top: number
    width: number
    height: number
}

interface CaretCapableDocument extends Document {
    caretRangeFromPoint?: (x: number, y: number) => Range | null
    caretPositionFromPoint?: (x: number, y: number) => { offsetNode: Node; offset: number } | null
}

function isWidgetElement(el: Element): boolean {
    return Boolean(el.closest(WIDGET_SELECTOR))
}

/** 该元素是否为需要给反馈按钮让位的页面内容 */
function isContentElement(el: Element): boolean {
    if (isWidgetElement(el)) return false
    return el.matches(CONTENT_SELECTOR) || Boolean(el.closest(CONTENT_SELECTOR))
}

/** 取该坐标处最近的文本节点（用于判断按钮是否压着文字） */
function caretTextNodeAt(x: number, y: number): Text | null {
    const doc = document as CaretCapableDocument
    let node: Node | null = null
    if (typeof doc.caretRangeFromPoint === 'function') {
        node = doc.caretRangeFromPoint(x, y)?.startContainer ?? null
    } else if (typeof doc.caretPositionFromPoint === 'function') {
        node = doc.caretPositionFromPoint(x, y)?.offsetNode ?? null
    }
    return node && node.nodeType === Node.TEXT_NODE ? (node as Text) : null
}

/** 文字节点是否实际渲染在该坐标上（按文字矩形判断，空白区域不算） */
function textNodeCoversPoint(node: Text, x: number, y: number): boolean {
    if (!node.nodeValue?.trim()) return false
    const range = document.createRange()
    range.selectNodeContents(node)
    return Array.from(range.getClientRects()).some(
        (rect) => x >= rect.left - 0.5 && x <= rect.right + 0.5 && y >= rect.top && y <= rect.bottom,
    )
}

/** 该坐标处是否有可见文字（优先用光标命中，取不到文本节点时回退到元素直连文本节点） */
function textCoversPoint(x: number, y: number, stack: Array<Element | null>): boolean {
    const caretNode = caretTextNodeAt(x, y)
    if (caretNode && textNodeCoversPoint(caretNode, x, y)) return true
    for (const el of stack) {
        if (!el) continue
        for (const child of Array.from(el.childNodes)) {
            if (child.nodeType === Node.TEXT_NODE && textNodeCoversPoint(child as Text, x, y)) return true
        }
    }
    return false
}

/** 该坐标处是否压着页面内容（文字、控件、图片等） */
function contentCoversPoint(x: number, y: number): boolean {
    const stack = typeof document.elementsFromPoint === 'function'
        ? document.elementsFromPoint(x, y)
        : [document.elementFromPoint(x, y)]
    if (textCoversPoint(x, y, stack)) return true
    for (const el of stack) {
        if (el && isContentElement(el)) return true
    }
    return false
}

/** 按钮完整展开时（未收起）占据的区域：取按钮的布局位置，不受收起 transform 影响 */
function restingRect(dockRect: DOMRect, fab: HTMLElement): Rect {
    return {
        left: dockRect.left + fab.offsetLeft,
        top: dockRect.top + fab.offsetTop,
        width: fab.offsetWidth,
        height: fab.offsetHeight,
    }
}

/** 探测采样点：按钮圆形区域 + 安全间距内均匀取点 */
function samplePoints(rect: Rect): Array<[number, number]> {
    const left = rect.left - PROBE_PAD
    const top = rect.top - PROBE_PAD
    const size = rect.width + PROBE_PAD * 2
    const centerX = rect.left + rect.width / 2
    const centerY = rect.top + rect.height / 2
    const radius = rect.width / 2 + PROBE_PAD
    const points: Array<[number, number]> = [[centerX, centerY]]
    for (let row = 0; row < 4; row++) {
        for (let col = 0; col < 4; col++) {
            const x = left + ((col + 0.5) / 4) * size
            const y = top + ((row + 0.5) / 4) * size
            // 圆形按钮的四个角不在按钮覆盖范围内，按半径过滤
            if (Math.hypot(x - centerX, y - centerY) <= radius) points.push([x, y])
        }
    }
    return points
}

/**
 * 监听页面内容变化，返回反馈按钮是否应与内容重叠而收起。
 * @param dockRef 反馈按钮所在的贴边容器（.feedback-dock）
 */
export function useFeedbackCrowding(dockRef: Ref<HTMLElement | null>): Ref<boolean> {
    // 初始按「已压着内容」收起：页面内容首帧渲染前不遮挡页面，探测到角落空闲后再滑出
    const crowded = ref(true)

    let observer: MutationObserver | null = null
    let timer: number | null = null
    let scheduled = false
    let lastProbeAt = 0
    let disposed = false

    function probe(): boolean {
        const dock = dockRef.value
        const fab = dock?.querySelector<HTMLElement>(FAB_SELECTOR)
        if (!dock || !fab) return false
        const dockRect = dock.getBoundingClientRect()
        if (!dockRect.width || !dockRect.height || !fab.offsetWidth || !fab.offsetHeight) return false
        const rect = restingRect(dockRect, fab)
        // 按钮展开时会挡住命中测试，探测期间让它让出命中（同步增删，不产生绘制）
        dock.classList.add(PROBING_CLASS)
        try {
            return samplePoints(rect).some(([x, y]) => {
                if (x <= 0 || y <= 0 || x >= window.innerWidth || y >= window.innerHeight) return false
                return contentCoversPoint(x, y)
            })
        } finally {
            dock.classList.remove(PROBING_CLASS)
        }
    }

    function run() {
        if (disposed) return
        lastProbeAt = performance.now()
        const covered = probe()
        if (covered !== crowded.value) crowded.value = covered
    }

    function schedule(delay = PROBE_INTERVAL) {
        if (disposed || scheduled) return
        scheduled = true
        const wait = delay > 0 ? delay : Math.max(0, PROBE_INTERVAL - (performance.now() - lastProbeAt))
        timer = window.setTimeout(() => {
            scheduled = false
            timer = null
            run()
        }, wait)
    }

    function onScroll() {
        schedule()
    }

    function onResize() {
        schedule(0)
    }

    /** 窗口重新可见时页面可能已在后台完成渲染/滚动 */
    function onVisibilityChange() {
        if (!document.hidden) schedule(0)
    }

    onMounted(() => {
        // 页面内容异步渲染、弹窗/抽屉挂载、列表滚动都会改变按钮下方的内容
        observer = new MutationObserver((records) => {
            // 反馈组件自身的变化不影响按钮位置判定
            if (records.every((record) => !(record.target instanceof Element) || isWidgetElement(record.target))) return
            schedule()
        })
        observer.observe(document.body, { childList: true, subtree: true })
        window.addEventListener('scroll', onScroll, true)
        window.addEventListener('resize', onResize)
        document.addEventListener('visibilitychange', onVisibilityChange)
        schedule(0)
    })

    onBeforeUnmount(() => {
        disposed = true
        observer?.disconnect()
        observer = null
        if (timer !== null) window.clearTimeout(timer)
        timer = null
        window.removeEventListener('scroll', onScroll, true)
        window.removeEventListener('resize', onResize)
        document.removeEventListener('visibilitychange', onVisibilityChange)
    })

    return crowded
}