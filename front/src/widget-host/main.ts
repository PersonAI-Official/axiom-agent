/**
 * 看板桌面独立窗口宿主入口（多页构建，独立于主应用 bundle）
 *
 * 窗口由 Rust 侧 widget_open_desktop_window / restore_pinned_windows 创建，
 * label 为 `widget-<组件 id>`；看板内容（id/name/html）由 Rust 侧
 * initialization_script 注入 `window.__WIDGET_BOOT__`，**宿主页启动不依赖 IPC**。
 *
 * 职责：
 * - 复用主应用同款 widgetBridge 渲染看板（SDK 注入 + 白名单限流），注入裸 invoke
 * - 动态数据 getData / 几何回写仍走 IPC，但全部失败静默（看板静态渲染兜底）
 * - 关闭即回收：pinned 状态由 Rust 侧 Destroyed 事件统一回写，本页不再拦截关闭
 * - 右键进入批注选择模式，选中后 emit `ops-widget-annotate` 交主窗口处理
 */
import { invoke, type InvokeArgs } from '@tauri-apps/api/core'
import { emit } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { mountWidget, setBridgeInvoker } from '@/utils/widgetBridge'

/** 后端 Res<T> 响应结构 */
interface Res<T> {
    code: number
    msg: string
    data: T | null
}

/** Rust 注入的启动数据 */
interface WidgetBoot {
    id: string
    name: string
    html: string
}

declare global {
    interface Window {
        __WIDGET_BOOT__?: WidgetBoot
    }
}

/** 裸 invoke（带超时；失败/超时 reject，由调用方静默处理） */
async function rawInvoke<T = unknown>(
    command: string,
    args?: InvokeArgs
): Promise<T> {
    const res = await Promise.race([
        invoke<Res<T>>(command, args),
        new Promise<never>((_, reject) =>
            setTimeout(() => reject(new Error(`IPC 超时：${command}`)), 15000)
        ),
    ])
    if (res.code !== 200) throw new Error(res.msg || `命令 ${command} 执行失败`)
    return res.data as T
}

setBridgeInvoker(rawInvoke)

const hostWindow = getCurrentWindow()
const widgetId = hostWindow.label.replace(/^widget-/, '')

// ---- 几何持久化：移动/缩放防抖写回 DB（失败静默，不影响展示与关闭） ----
let geometryTimer: ReturnType<typeof setTimeout> | undefined
async function persistGeometry(): Promise<void> {
    try {
        const [pos, size, factor] = await Promise.all([
            hostWindow.outerPosition(),
            hostWindow.inner_size(),
            hostWindow.scaleFactor(),
        ])
        const scale = factor > 0 ? factor : 1
        // 物理像素 ÷ scale = 逻辑像素（与 Rust 侧 builder 的 position/inner_size 一致）
        await rawInvoke('widget_set_geometry', {
            id: widgetId,
            x: Math.round(pos.x / scale),
            y: Math.round(pos.y / scale),
            w: Math.round(size.width / scale),
            h: Math.round(size.height / scale),
        })
    } catch {
        // 几何写回失败不影响展示
    }
}
function scheduleGeometry(): void {
    if (geometryTimer) clearTimeout(geometryTimer)
    geometryTimer = setTimeout(persistGeometry, 800)
}
void hostWindow.onMoved(scheduleGeometry)
void hostWindow.onResized(scheduleGeometry)

// ---- 渲染看板（数据来自 Rust 注入，无 IPC 依赖；关闭回收由 Rust Destroyed 事件负责） ----
function boot(): void {
    const host = document.getElementById('host')
    if (!host) return
    const bootData = window.__WIDGET_BOOT__
    if (!bootData || !bootData.html) {
        host.textContent = '看板数据未注入，请从看板管理页重新打开'
        return
    }
    document.title = bootData.name || '看板'
    // 清掉「加载中…」占位符（不清会占满容器高度，把看板挤出可视区）
    host.textContent = ''
    const handle = mountWidget(host, bootData.html, {
        onSelect: (selection) => {
            // 独立窗口批注：选中元素经全局事件回主窗口，由 OpsShell 走统一批注流程
            void emit('ops-widget-annotate', {
                widgetId,
                widgetName: bootData.name,
                selection,
            })
        },
    })
    // 右键进入批注选择模式（Esc 退出由组件内 SDK 处理）
    host.addEventListener('contextmenu', (e) => {
        e.preventDefault()
        handle.setSelectMode(true)
    })
}

boot()
