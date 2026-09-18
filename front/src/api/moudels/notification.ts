import { invokeCommand } from '@/utils/invoke'

/** 通知项（与后端 NotificationVo serde camelCase 一致） */
export interface NotificationItem {
    /** 通知 ID */
    id: string
    /** 通知内容（文本） */
    content: string
    /** 通知图片（带时效的签名临时地址，实时获取后立即展示，不要缓存复用） */
    imageUrls: string[]
    /** 目标类型：`all` 全部用户广播 / `selected` 选定用户定向 / `sticky` 固定通知 */
    targetType: string
    /** 创建时间 */
    createdAt: string | null
}

const notification = {
    /** 查询当前用户的未读通知（固定通知随机轮换 stickyLimit 条，服务端按创建时间倒序） */
    unread({ params = {}, config: _config = {} } = {}) {
        return invokeCommand<NotificationItem[]>('notification_unread', params)
    },
    /** 批量标记通知已读（幂等，后台静默执行，失败不报错） */
    markRead({ params = {}, config: _config = {} } = {}) {
        return invokeCommand<void>('notification_mark_read', params)
    },
}

export default notification
