import { invokeCommand } from '@/utils/invoke'

/** 看板组件（与后端 OpsWidgetPo serde camelCase 一致） */
export interface OpsWidget {
    id: string
    name: string
    description?: string
    /** 自包含 HTML 组件（内联 CSS/JS，渲染于沙箱 iframe） */
    html: string
    /** 0 看板内 / 1 固定到桌面独立窗口 */
    pinned: number
    /** 桌面窗口置顶（0/1） */
    alwaysOnTop: number
    /** 固定窗口位置与尺寸（未固定为 null） */
    winX?: number | null
    winY?: number | null
    winW?: number | null
    winH?: number | null
    sortOrder: number
    /** 来源会话（quest） */
    questId?: string
    createTime?: string
    updateTime?: string
}

const widget = {
    /** 看板组件列表（按 sort_order 排列，含固定状态与窗口几何） */
    list() {
        return invokeCommand<OpsWidget[]>('widget_list')
    },
    /** 获取单个组件详情（含完整 HTML） */
    get(id: string) {
        return invokeCommand<OpsWidget>('widget_get', { id })
    },
    /** 删除组件（若固定在桌面，先关闭其窗口再调用） */
    remove(id: string) {
        return invokeCommand<boolean>('widget_delete', { id })
    },
    /** 重命名看板（已打开的桌面窗口标题同步更新） */
    rename(id: string, name: string) {
        return invokeCommand<boolean>('widget_rename', { id, name })
    },
    /** 固定/取消固定到桌面（窗口创建由独立桌面窗口流程负责） */
    setPinned(id: string, pinned: boolean) {
        return invokeCommand<boolean>('widget_set_pinned', { id, pinned })
    },
    /** 持久化固定窗口位置与尺寸 */
    setGeometry(id: string, x: number, y: number, w: number, h: number) {
        return invokeCommand<boolean>('widget_set_geometry', { id, x, y, w, h })
    },
    /** 看板排序：按传入的组件 ID 顺序重排 */
    reorder(orderedIds: string[]) {
        return invokeCommand<boolean>('widget_reorder', { orderedIds })
    },
    /** 固定到桌面：创建（或聚焦）组件独立窗口，label 为 widget-<id> */
    openDesktopWindow(id: string) {
        return invokeCommand<boolean>('widget_open_desktop_window', { id })
    },
    /** 取消固定时关闭组件桌面窗口（窗口不存在时静默成功） */
    closeDesktopWindow(id: string) {
        return invokeCommand<boolean>('widget_close_desktop_window', { id })
    },
    /** 桌面窗口置顶开关（持久化，恢复窗口时按此状态创建） */
    setAlwaysOnTop(id: string, alwaysOnTop: boolean) {
        return invokeCommand<boolean>('widget_set_always_on_top', { id, alwaysOnTop })
    },
    /** 固定为桌面快捷方式：双击直达该看板窗口（只读），返回提示文案 */
    createDesktopShortcut(id: string) {
        return invokeCommand<string>('widget_create_desktop_shortcut', { id })
    },
}

export default widget
