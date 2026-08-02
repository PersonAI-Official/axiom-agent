/**
 * 桌面通知集成
 *
 * 监听后端 `ops_desktop_notify` 事件（DesktopNotifier 渠道推送），
 * 通过 Tauri notification 插件展示系统原生通知；
 * 同时以 ElNotification 作为应用内可视兜底。
 */
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import {
    isPermissionGranted,
    requestPermission,
    sendNotification,
} from '@tauri-apps/plugin-notification'
import { ElNotification } from 'element-plus'
import { isTauri } from './tauri'

/** 后端 NotifyMessage payload（serde camelCase） */
interface NotifyMessagePayload {
    alertId: string
    level: string
    serverName: string
    title: string
    message: string
    triggeredAt: string
}

/** 告警级别 → 颜色 / 图标映射 */
const levelMeta: Record<string, { type: 'error' | 'warning' | 'info'; label: string }> = {
    critical: { type: 'error', label: '严重' },
    warning: { type: 'warning', label: '警告' },
    info: { type: 'info', label: '信息' },
}

let started = false
let unlisten: UnlistenFn | null = null

/** 请求系统通知权限（Tauri 环境下） */
async function ensurePermission(): Promise<boolean> {
    if (!isTauri) return false
    try {
        let granted = await isPermissionGranted()
        if (!granted) {
            const permission = await requestPermission()
            granted = permission === 'granted'
        }
        return granted
    } catch {
        return false
    }
}

/** 处理桌面通知事件 */
function handleNotify(payload: NotifyMessagePayload) {
    const meta = levelMeta[payload.level] ?? levelMeta.info

    // 1. 应用内 ElNotification 兜底（始终展示）
    ElNotification({
        title: `[${meta.label}] ${payload.serverName} - ${payload.title}`,
        message: payload.message,
        type: meta.type,
        duration: payload.level === 'critical' ? 0 : 6000,
        position: 'bottom-right',
    })

    // 2. 系统原生通知（Tauri 环境）
    if (isTauri) {
        void ensurePermission().then((ok) => {
            if (!ok) return
            try {
                sendNotification({
                    title: `[${meta.label}] ${payload.serverName}`,
                    body: `${payload.title}\n${payload.message}`,
                })
            } catch {
                /* 原生通知发送失败时静默（已有 ElNotification 兜底） */
            }
        })
    }
}

/** 启动桌面通知监听（全局仅一次） */
export async function startDesktopNotifyListener(): Promise<void> {
    if (started || !isTauri) return
    started = true
    // 预请求权限，避免首次告警时延迟
    void ensurePermission()
    unlisten = await listen<NotifyMessagePayload>('ops_desktop_notify', (e) => {
        handleNotify(e.payload)
    })
}

/** 停止监听（仅在应用卸载时调用） */
export function stopDesktopNotifyListener() {
    if (unlisten) {
        unlisten()
        unlisten = null
    }
    started = false
}
