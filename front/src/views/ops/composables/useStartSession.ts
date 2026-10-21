import { useOpsChatStore } from '../stores/chat'
import { useOpsNavStore } from '../stores/nav'

/**
 * 「开始会话」类入口的统一路径（task-83）。
 *
 * **背景（用户真机反馈）**：看板的「对话新建看板 / 开始对话创建」、服务器/数据源详情抽屉与
 * 告警详情的「对话运维」等入口，此前**只做页面跳转**（`opsNav.go('chat')`），压根没建会话；
 * 进入对话页后由 `views/ops/stores/chat/session.ts` 的 `init()` 兜底选中
 * 「列表首条未归档会话」—— 而后端列表按 `create_time DESC` 返回
 * （`crates/crab-storage/src/mapper/ops_chat_session.rs:44`），渠道会话（`我的微信`）
 * 既常是最晚创建、又 `active=true`，于是这些入口**把渠道会话当成默认会话打开**。
 *
 * 因此这类入口一律走本函数：**先用 `chat.newSession` 新建一条普通会话并选中**
 * （与左侧「新建会话」按钮**完全同一条创建路径**，不新写第二套创建逻辑），再跳转对话页。
 * 渠道会话只应由渠道侧（微信入站 / `/新会话`）或用户在列表里显式点开。
 *
 * `serverIds` / `datasourceIds` 由入口按自身上下文可选传入（如服务器详情带上该服务器），
 * 不传＝空绑定（与 `openChatWithDatasource` / 看板批注的既有口径一致）。
 */
export function useStartSession() {
    const chat = useOpsChatStore()
    const nav = useOpsNavStore()

    async function startNewSession(
        options: { serverIds?: string[]; datasourceIds?: string[]; title?: string } = {}
    ) {
        await chat.newSession(options.serverIds ?? [], options.title ?? '新会话', options.datasourceIds)
        nav.go('chat')
    }

    return { startNewSession }
}