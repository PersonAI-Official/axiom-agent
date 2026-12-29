/**
 * 表格横向滚动手感增强（全局委托，只作用于 `.table-scroll`）
 *
 * 背景：运维表格列多（状态 / 名称 / 地址 / 指标 / 趋势 / 告警 / 主机 / 操作），
 * macOS 默认「悬浮滚动条」不滚动时不显示，用户既拖不到、鼠标滚轮又只会纵向滚页面，
 * 于是右侧列（尤其操作列）看起来「滚不动」。
 *
 * 滚轮职责：
 * 1) 普通滚轮在表格上 → 滚动外层页面（上下），由本文件手动转发：全局
 *    `overscroll-behavior: contain` 会让 `.table-scroll`（横向滚动容器）把滚轮吞掉，
 *    不再向 `.main-inner--page` 冒泡，导致鼠标在表格里滚不动页面；
 * 2) Shift + 滚轮 → 横向滚动表格；
 * 3) 在表格上按住拖拽 → 横向平移，拖拽后吞掉这次 click，避免误触打开详情抽屉。
 *
 * 滚动条本身在 `style/ops.scss` 里显式声明高度，切换成常驻可拖拽的滚动条。
 */
const DRAG_THRESHOLD = 4

function xScroller(target: EventTarget | null): HTMLElement | null {
    const element = target as HTMLElement | null
    const scroller = element?.closest?.('.table-scroll') as HTMLElement | null
    if (!scroller) return null
    // 没有横向溢出时不接管，交回浏览器默认行为
    if (scroller.scrollWidth <= scroller.clientWidth + 1) return null
    return scroller
}

export function attachTableScroll(): () => void {
    function onWheel(e: WheelEvent) {
        const target = e.target as HTMLElement | null
        const table = target?.closest?.('.table-scroll') as HTMLElement | null
        if (!table) return
        const page = target?.closest?.('.main-inner--page') as HTMLElement | null

        if (!e.shiftKey) {
            // 普通滚轮：手动把纵向滚动转发给页面（表格容器会吞掉滚轮，见文件头说明）
            if (Math.abs(e.deltaY) <= Math.abs(e.deltaX)) return
            // 表格自身有纵向溢出时交给浏览器默认滚动（在数据区内部滚动，不带动整页）
            if (table.scrollHeight > table.clientHeight + 1) return
            if (!page || page.scrollHeight <= page.clientHeight + 1) return
            page.scrollTop += e.deltaY
            e.preventDefault()
            return
        }

        // Shift + 滚轮：横向滚动表格
        const scroller = table
        if (scroller.scrollWidth <= scroller.clientWidth + 1) return
        const delta = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY
        if (delta === 0) return
        const max = scroller.scrollWidth - scroller.clientWidth
        const next = scroller.scrollLeft + delta
        if (next < 0 || next > max) return
        scroller.scrollLeft = next
        e.preventDefault()
    }

    let scroller: HTMLElement | null = null
    let startX = 0
    let startLeft = 0
    let dragging = false
    let swallowClick = false

    function onPointerDown(e: PointerEvent) {
        if (e.button !== 0) return
        const target = e.target as HTMLElement | null
        // 点在按钮/链接/输入框/表头排序上时不接管
        if (target?.closest('button, a, input, select, textarea, .el-select, .el-dropdown')) return
        scroller = xScroller(e.target)
        if (!scroller) return
        startX = e.clientX
        startLeft = scroller.scrollLeft
        dragging = false
    }

    function onPointerMove(e: PointerEvent) {
        if (!scroller) return
        const dx = e.clientX - startX
        if (!dragging && Math.abs(dx) < DRAG_THRESHOLD) return
        dragging = true
        scroller.scrollLeft = startLeft - dx
        scroller.classList.add('is-dragging')
        e.preventDefault()
    }

    function onPointerUp() {
        if (!scroller) return
        scroller.classList.remove('is-dragging')
        if (dragging) swallowClick = true
        scroller = null
        dragging = false
    }

    // 拖拽结束后浏览器还会补一个 click：吞掉它，避免误开详情抽屉
    function onClickCapture(e: MouseEvent) {
        if (!swallowClick) return
        swallowClick = false
        e.preventDefault()
        e.stopPropagation()
    }

    window.addEventListener('wheel', onWheel, { passive: false })
    window.addEventListener('pointerdown', onPointerDown, true)
    window.addEventListener('pointermove', onPointerMove, true)
    window.addEventListener('pointerup', onPointerUp, true)
    window.addEventListener('click', onClickCapture, true)
    return () => {
        window.removeEventListener('wheel', onWheel)
        window.removeEventListener('pointerdown', onPointerDown, true)
        window.removeEventListener('pointermove', onPointerMove, true)
        window.removeEventListener('pointerup', onPointerUp, true)
        window.removeEventListener('click', onClickCapture, true)
    }
}
