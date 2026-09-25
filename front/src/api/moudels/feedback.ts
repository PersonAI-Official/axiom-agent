import { invokeCommand } from '@/utils/invoke'

/** 反馈会话消息（messageType: 0=用户 1=管理员；images 为 base64 图片列表） */
export interface FeedbackMessage {
    id?: string
    messageType?: number
    content?: string
    images: string[]
    createdAt?: string
    /** 反馈来源（仅用户消息有值）：public=官网，其余为客户端产品编码；管理员回复为空 */
    source?: string
}

/** 反馈会话消息分页（第 1 页为最新一页，items 按时间升序） */
export interface FeedbackMessagesPage {
    items: FeedbackMessage[]
    total: number
    /** 是否存在更早历史（递增页码加载并前插展示） */
    hasMore: boolean
}

const feedback = {
    /** 未读回复数（启动/回到前台低频轮询，>0 时反馈入口显示红点） */
    unreadCount() {
        return invokeCommand<number>('feedback_unread_count')
    },
    /** 分页拉取会话历史消息（查看即已读，管理员回复自动置为已读） */
    messages(page = 1, pageSize = 20) {
        return invokeCommand<FeedbackMessagesPage>('feedback_messages', { page, pageSize })
    },
    /** 发送反馈消息，返回已保存的消息（直接追加到会话尾部） */
    sendMessage(content: string, images?: string[]) {
        return invokeCommand<FeedbackMessage>('feedback_send_message', { content, images })
    },
}

export default feedback
