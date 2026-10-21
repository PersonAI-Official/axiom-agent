/**
 * 看板组件批注：选中区域信息 → 用户输入调整要求 → 组装批注上下文 → 对话页自动发送
 *
 * 两个入口共用：
 * - 看板页卡片「批注」按钮（主窗口内选择 + prompt）
 * - 桌面独立窗口右键进入选择模式，选中后经 Tauri 事件 `ops-widget-annotate` 回主窗口
 */
import { nextTick } from 'vue'
import { ElMessageBox } from 'element-plus'
import type { WidgetSelection } from '@/utils/widgetBridge'
import { useOpsNavStore } from '../stores/nav'
import { useOpsChatStore } from '../stores/chat'

export interface WidgetAnnotatePayload {
    widgetId: string
    widgetName: string
    selection: WidgetSelection
}

/** 组装批注上下文：智能体据此 getBoard → 只改选中区域 → updateBoard */
export function composeAnnotateText(p: WidgetAnnotatePayload, requirement: string): string {
    const cls = p.selection.className ? ` class="${p.selection.className}"` : ''
    return [
        `【看板批注】请修改看板「${p.widgetName}」（id=${p.widgetId}）中选中的区域：`,
        `- 修改要求：${requirement}`,
        `- 选中元素：<${p.selection.tag}${cls}>${p.selection.text ? `，文本：「${p.selection.text}」` : ''}`,
        `- 元素 selector：${p.selection.selector}`,
        `- 元素 HTML 片段：${p.selection.html}`,
        '处理方式：先用 getBoard 获取该看板完整 HTML，仅调整选中元素相关的结构与样式（其余内容保持原样），再用 updateBoard 整体写回。',
    ].join('\n')
}

/** 批注完整流程：弹窗收集修改要求 → 跳对话页 →（必要时新建会话）→ 自动发送 */
export async function runWidgetAnnotate(p: WidgetAnnotatePayload): Promise<void> {
    const target = `<${p.selection.tag}${p.selection.className ? '.' + p.selection.className.trim().split(/\s+/)[0] : ''}>`
    let requirement: string
    try {
        const { value } = await ElMessageBox.prompt(
            `选中：${target}${p.selection.text ? `「${p.selection.text}」` : ''}`,
            `批注看板「${p.widgetName}」`,
            {
                confirmButtonText: '发送到对话',
                cancelButtonText: '取消',
                inputPlaceholder: '描述对选中区域的调整，例如：把这里的数字调大并改成橙色',
                inputValidator: (v: string) => (!!v && !!v.trim()) || '请输入修改要求',
            }
        )
        requirement = value.trim()
    } catch {
        return // 用户取消
    }

    const nav = useOpsNavStore()
    const chat = useOpsChatStore()
    nav.go('chat')
    await nextTick()
    // 无进行中的会话时先建一个（空绑定：批注针对看板，不预设目标服务器）。
    // task-83：**当前停在渠道会话时也必须另建普通会话** —— 渠道会话（「我的微信」）由微信侧驱动，
    // 批注若复用它会把看板批注发进微信会话；判定沿用 store 的 `sessionKindOfId`，不另立标准。
    const currentIsChannel = !!chat.current && chat.sessionKindOfId(chat.current.id) === 'channel'
    if (!chat.current || currentIsChannel) {
        await chat.newSession([], '看板批注')
    }
    await chat.send(composeAnnotateText(p, requirement))
}
