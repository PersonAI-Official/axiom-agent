/**
 * 滚轮兜底救援（全局委托）
 *
 * 背景：对话页的执行卡片 / 模型下拉等区域曾多次出现「滚轮被吞」——某个监听器对
 * wheel 调用了 preventDefault，但实际没有任何东西滚动（死区）。浏览器对被
 * preventDefault 的滚轮不再执行默认滚动，用户观感就是「鼠标悬在这里滚不动」。
 *
 * 策略：在 window 冒泡阶段（最后执行）检查 e.defaultPrevented：
 *  - 未被 preventDefault → 浏览器默认行为已生效，不干预；
 *  - 已被 preventDefault → 从事件目标向上找最近的「纵向可滚动」祖先
 *    （overflow-y: auto/scroll 且内容溢出），若还能朝手势方向滚动，则手动补上滚动，
 *    相当于替被吞掉的默认行为兜底；
 *  - 已知会合法接管滚轮的容器（表格横向滚动 .table-scroll 由 useTableScroll 自己
 *    转发纵滚）直接跳过，避免二次滚动。
 *
 * 本文件只做「补滚动」，从不 preventDefault，也不打断任何既有监听器。
 */

const SKIP_SELECTOR = '.table-scroll, [data-wheel-rescue-skip]'

function nearestScrollableAncestor(start: HTMLElement): HTMLElement | null {
    let el: HTMLElement | null = start
    while (el && el !== document.body && el !== document.documentElement) {
        if (el.scrollHeight > el.clientHeight + 1) {
            const overflowY = getComputedStyle(el).overflowY
            if (overflowY === 'auto' || overflowY === 'scroll') return el
        }
        el = el.parentElement
    }
    // html/body 兜底：页面本身可滚时也允许救援
    const doc = document.scrollingElement as HTMLElement | null
    if (doc && doc.scrollHeight > doc.clientHeight + 1) return doc
    return null
}

export function attachWheelRescue(): () => void {
    function onWheel(e: WheelEvent) {
        if (!e.defaultPrevented) return
        const target = e.target as HTMLElement | null
        if (!target || typeof target.closest !== 'function') return
        if (target.closest(SKIP_SELECTOR)) return

        const deltaY = Math.abs(e.deltaY) >= Math.abs(e.deltaX) ? e.deltaY : 0
        if (deltaY === 0) return

        const scroller = nearestScrollableAncestor(target)
        if (!scroller) return
        const max = scroller.scrollHeight - scroller.clientHeight
        const before = scroller.scrollTop
        const next = Math.min(Math.max(before + deltaY, 0), max)
        if (next !== before) scroller.scrollTop = next
    }

    window.addEventListener('wheel', onWheel, { passive: false })
    return () => {
        window.removeEventListener('wheel', onWheel)
    }
}
