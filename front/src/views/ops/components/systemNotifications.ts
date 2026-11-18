/**
 * 系统通知：基于服务端通知（crab-serverapi notification 模块）拉取与分组
 *
 * 分为三类展示，每次启动最多加载：
 * - 固定通知（sticky，常驻展示给全部用户，如产品介绍）：服务端随机轮换只返回 3 条；
 * - 全部通知（all，全部用户广播）与指定通知（selected，选定用户定向）：最多取 3 条。
 *
 * 已加载的通知统一批量调用已读接口（幂等；固定通知不受已读影响仍会返回），
 * 未加载完的剩余未读下次启动继续弹出。
 */
import notificationApi, { type NotificationItem } from '@/api/moudels/notification'
import configApi from '@/api/moudels/config'
import { usePersonAiStore } from '../stores/personAi'

/** 每次加载的各类通知条数上限 */
export const NOTIFICATION_LOAD_LIMIT = 3

/** 通知显示配置键（系统配置-系统配置，'false' 为隐藏，缺省或其他值均视为显示） */
const NOTIFY_DISPLAY_CONFIG_KEY = 'notifyDisplayEnabled'

/** 通知显示是否开启（读取系统配置，读取失败按默认显示处理） */
export async function isNotificationDisplayEnabled(): Promise<boolean> {
    try {
        const list = (await configApi.getConfigList()) ?? []
        const item = Array.isArray(list)
            ? list.find((cfg) => cfg.configKey === NOTIFY_DISPLAY_CONFIG_KEY)
            : null
        return item?.configValue !== 'false'
    } catch {
        return true
    }
}

/** 永久关闭通知弹窗：置系统配置「通知显示」为隐藏（失败时 invoke 层已提示并抛错） */
export function disableNotificationDisplay(): Promise<unknown> {
    return configApi.updateSystemConfig({ notifyDisplayEnabled: false })
}

/** 通知类别：固定通知 / 全部通知 / 指定通知 */
export type NotificationCategory = 'sticky' | 'all' | 'selected'

/** 类别中文名（弹窗页签展示） */
const CATEGORY_LABELS: Record<NotificationCategory, string> = {
    sticky: '固定通知',
    all: '全部通知',
    selected: '指定通知',
}

/** 服务端 targetType → 展示类别（未知类型按定向通知处理） */
function toCategory(targetType: string): NotificationCategory {
    if (targetType === 'sticky') return 'sticky'
    if (targetType === 'all') return 'all'
    return 'selected'
}

/** 一组同类通知（弹窗一个页签的内容） */
export interface NotificationGroup {
    category: NotificationCategory
    label: string
    items: NotificationItem[]
}

/** 拉取未读通知并按类别分组（各类最多 NOTIFICATION_LOAD_LIMIT 条，仅返回非空分组） */
export async function loadNotificationGroups(): Promise<NotificationGroup[]> {
    const personAi = usePersonAiStore()
    if (!personAi.canUse('serverNotifications')) return []
    let items: NotificationItem[]
    try {
        items =
            (await notificationApi.unread({
                params: { stickyLimit: NOTIFICATION_LOAD_LIMIT },
            })) ?? []
    } catch {
        // 拉取失败（后端已降级为空列表，这里兜底）：不打扰用户，直接视为无通知
        return []
    }
    if (!Array.isArray(items)) return []

    const byCategory = new Map<NotificationCategory, NotificationItem[]>()
    for (const item of items) {
        const category = toCategory(item.targetType)
        const list = byCategory.get(category) ?? []
        if (list.length < NOTIFICATION_LOAD_LIMIT) list.push(item)
        byCategory.set(category, list)
    }

    // 页签固定顺序：固定通知 → 全部通知 → 指定通知
    const order: NotificationCategory[] = ['sticky', 'all', 'selected']
    return order
        .filter((category) => (byCategory.get(category)?.length ?? 0) > 0)
        .map((category) => ({
            category,
            label: CATEGORY_LABELS[category],
            items: byCategory.get(category)!,
        }))
}

/** 批量标记通知已读（幂等，后台静默执行：失败不提示，未读下次启动会重新返回） */
export function markNotificationsRead(items: NotificationItem[]): void {
    const ids = items.map((item) => item.id).filter((id) => id && id.trim())
    if (!ids.length) return
    notificationApi.markRead({ params: { ids } }).catch(() => {
        /* 已读标记失败静默忽略，下次拉取未读时会重新返回 */
    })
}
