import type { AskUserInfo, ChatMessage, ExecStatus, FileDownloadInfo, SubAgentRef, SubAgentExecution, ToolCallInfo } from '../../types'

// ---- 事件 payload 类型（与 src-tauri ops_handlers.rs 推送点一致） ----

/** ops_command_finished（仅 remoteRunCommand 推送；文件类工具结果由后续 TEXT_MESSAGE 总结承担） */
export interface OpsCommandFinishedPayload {
    executorId: string
    /** completed / failed / cancelled */
    status: string
    output?: string
}

/** agui-event 扁平 payload（AguiEvent #[serde(tag = "type")] camelCase） */
export type AguiPayload = Record<string, unknown>

/** 事件路由索引项 */
export interface MsgRef {
    sessionId: string
    messageId: string
    /** 确认流挂载的工具调用 ID（remoteRunCommand/localRunCommand 合并确认卡时按工具条目路由） */
    toolCallId?: string
}

export function mapExecStatus(status: string): ExecStatus {
    switch (status) {
    case 'completed':
        return 'success'
    case 'failed':
        return 'failed'
    case 'blocked':
        return 'blocked'
    case 'cancelled':
        return 'cancelled'
    default:
        return 'pending'
    }
}

/** 后端会话时间（UTC "YYYY-MM-DD HH:MM:SS"）→ 前端 ms */
export function parseSessionTime(t?: string): number {
    if (!t) return Date.now()
    const ms = Date.parse(t.replace(' ', 'T') + 'Z')
    return Number.isNaN(ms) ? Date.now() : ms
}

/** 工具调用参数 → 可读 JSON 字符串（渲染用，失败兜底为 String） */
export function formatToolArgs(args: unknown): string | undefined {
    if (args === undefined || args === null) return undefined
    if (typeof args === 'string') return args || undefined
    try {
        return JSON.stringify(args, null, 2)
    } catch {
        return String(args)
    }
}

/**
 * 解析 askUser 工具的 TOOL_CALL_END.result（JSON 字符串）为提问卡片数据。
 * 非 askUser 结果或解析失败返回 undefined；兼容 questions 数组的批量形式（取第一项）。
 * conversationId 取自事件 payload，供 answer_ask_user 恢复上下文（历史回放同样携带）。
 */
export function parseAskUserResult(result: string, conversationId?: string): AskUserInfo | undefined {
    if (!result) return undefined
    try {
        // 后端统一给工具结果加 "[工具名] " 前缀（tool_exec.rs build_tool_execution_request），先剥离再解析
        const parsed = JSON.parse(result.replace(/^\[[^\]]*\]\s*/, '')) as Record<string, unknown>
        if (!parsed || parsed.type !== 'askUser') return undefined
        const first =
            Array.isArray(parsed.questions) && parsed.questions.length
                ? (parsed.questions[0] as Record<string, unknown>)
                : parsed
        const question = typeof first?.question === 'string' ? first.question : ''
        if (!question) return undefined
        const options = Array.isArray(first.options)
            ? (first.options as unknown[]).filter((o): o is string => typeof o === 'string')
            : []
        return {
            question,
            reason: typeof first.reason === 'string' && first.reason ? first.reason : undefined,
            options,
            selectMode: first.selectMode === 'multi' ? 'multi' : 'single',
            conversationId: conversationId || undefined,
            answered: false,
        }
    } catch {
        return undefined
    }
}

/**
 * 解析 offerFileDownload 工具的 TOOL_CALL_END.result（JSON 字符串）为文件下载卡片数据。
 * 非法结果或缺失 path 时返回 undefined（失败调用的 result 是 error 文本，同样返回 undefined）。
 */
export function parseFileDownloadResult(result: string): FileDownloadInfo | undefined {
    if (!result) return undefined
    try {
        // 后端统一给工具结果加 "[工具名] " 前缀（tool_exec.rs build_tool_execution_request），先剥离再解析
        const parsed = JSON.parse(result.replace(/^\[[^\]]*\]\s*/, '')) as Record<string, unknown>
        const path = typeof parsed?.path === 'string' ? parsed.path.trim() : ''
        if (!path) return undefined
        const name =
            typeof parsed.name === 'string' && parsed.name
                ? parsed.name
                : path.split(/[\\/]/).pop() || path
        return {
            name,
            size: typeof parsed.size === 'number' && parsed.size >= 0 ? parsed.size : 0,
            path,
            extension: typeof parsed.extension === 'string' ? parsed.extension : '',
        }
    } catch {
        return undefined
    }
}

/** 子智能体历史分页大小（事件条数，约合 10~20 次子智能体执行） */
export const SUB_AGENT_PAGE_SIZE = 200

/**
 * 从 localRunCommand 的 result 文本解析后台执行 ID。
 * 兼容中文“执行ID: xxx”与英文 executorId="xxx" 两种格式，
 * 执行 ID 为 UUID（十六进制+连字符），避免把引号、右括号等尾部字符吃进结果。
 */
export function parseExecutorId(text: string): string | undefined {
    const matched = text.match(/执行ID[:：]\s*([0-9a-fA-F-]{8,})/i)
        || text.match(/executorId[:：=]\s*"?\s*([0-9a-fA-F-]{8,})/i)
    return matched?.[1]
}

/**
 * 从 remoteRunCommand 的 TOOL_CALL_END result（受理 VO JSON {executorId,status,message,output}）
 * 解析后台执行 ID。非 JSON 或无 executorId 时返回 undefined。
 */
export function parseExecVoExecutorId(text: string): string | undefined {
    if (!text) return undefined
    try {
        const parsed = JSON.parse(text) as Record<string, unknown>
        const id = parsed?.executorId
        return typeof id === 'string' && id ? id : undefined
    } catch {
        return undefined
    }
}

/** 从 remoteRunCommand 的受理 VO JSON 解析受理状态（running/completed/failed/...），非 JSON 返回 undefined */
export function parseExecVoStatus(text: string): string | undefined {
    if (!text) return undefined
    try {
        const parsed = JSON.parse(text) as Record<string, unknown>
        return typeof parsed?.status === 'string' ? parsed.status : undefined
    } catch {
        return undefined
    }
}

/** 判断 localRunCommand 结果是否为“转后台仍在运行”（超时或 asyncRun，result 内含拉取/停止提示语） */
export function detectDetachedRunning(toolName: string, text: string): boolean {
    if (toolName !== 'localRunCommand') return false
    // 提示语里的工具名同时匹配新旧两套（历史结果文本仍是加前缀前的旧名）
    return /(仍在运行|localGetConsoleOutput|localStopCommand|getCurrentConsoleOutput|stopCurrentCommand|继续拉取|停止执行)/.test(
        text
    )
}

/** 子智能体历史事件时间戳 → ms（无有效时间戳时回退 Date.now） */
export function subEventTs(p: AguiPayload): number {
    const t = typeof p.timestamp === 'string' ? p.timestamp : ''
    if (t) {
        const ms = Date.parse(t)
        if (!Number.isNaN(ms)) return ms
    }
    return Date.now()
}

export function subEventStr(v: unknown): string {
    return typeof v === 'string' ? v : ''
}

/** 按时间戳把子智能体卡片消息插入消息流（保持与主消息的时序交错） */
export function insertCardByTs(messages: ChatMessage[], msg: ChatMessage) {
    const idx = messages.findIndex((m) => m.ts > msg.ts)
    if (idx < 0) messages.push(msg)
    else messages.splice(idx, 0, msg)
}

/** 子智能体历史分页状态：sessionId -> 游标（nextSeq 为空=最新一页的起点） */
export interface SubAgentPageState {
    /** 下一页游标（本页最早事件的 sequence_no） */
    nextSeq?: number
    /** 是否还有更早的子智能体事件 */
    hasMore: boolean
    loading: boolean
}

let seq = 0
export function uid() {
    return `m-${Date.now()}-${++seq}`
}

/** 单条消息是否有可折叠的执行过程内容（思考/子智能体/命令/工具/结果等） */
export function hasProcessContent(msg: ChatMessage): boolean {
    return (
        !!msg.reasoning ||
        !!msg.subAgent ||
        !!msg.command ||
        !!msg.result ||
        (msg.toolCalls?.length ?? 0) > 0 ||
        (!!msg.pending && msg.confirmed && !msg.result)
    )
}

// ---- 固定卡判定（待用户操作的卡片在折叠区收起时仍固定显示在外面） ----

/** 工具权限确认卡：待确认 或 已确认未提交（等待同批）时固定显示在外面；决策完成（含拒绝）后回落折叠区内 */
export function isPinnedPermission(t: ToolCallInfo): boolean {
    if (!t.permission) return false
    return (
        t.permission.decision === 'pending' ||
        (t.permission.decision === 'confirmed' && !t.permission.submitted)
    )
}

/** askUser 提问卡：未回答时固定显示在外面；回答完成后回落折叠区内 */
export function isPinnedAskUser(t: ToolCallInfo): boolean {
    return !!t.askUser && !t.askUser.answered
}

/** localRunCommand/remoteRunCommand 脚本确认流：等待用户确认时固定显示在外面；确认/取消后回落折叠区内 */
export function isPinnedScriptConfirm(t: ToolCallInfo): boolean {
    return !!(t.command?.messageId && t.confirmPending)
}

/** 消息是否有固定卡（脚本执行确认 / askUser 提问 / 工具权限确认）需要显示在折叠区外 */
export function hasPinnedCards(msg: ChatMessage): boolean {
    // 待确认：pending 且未确认、无结果（blocked/cancelled 均已填 result，只显示徽标）
    const commandAwaitingConfirm =
        !!msg.command?.messageId && !!msg.pending && !msg.confirmed && !msg.result
    return (
        commandAwaitingConfirm ||
        (msg.toolCalls ?? []).some(
            (t) => isPinnedPermission(t) || isPinnedAskUser(t) || isPinnedScriptConfirm(t)
        )
    )
}

/**
 * 结果型卡片（看板 `createBoard` / `updateBoard`）：其卡片本身就是工作成果，
 * 回合收到最终回答后要从"执行过程"折叠区提升到**最终答复之前**渲染
 * （用户反馈：过程区一折叠卡片就看不见了），不随折叠隐藏。
 *
 * 注意与固定卡（`hasPinnedCards`）区分：固定卡是"等用户操作"（确认/提问）才临时露出，
 * 提升也不会影响「回合是否已收到最终回答」的判定。
 */
export function isResultCardTool(t: ToolCallInfo): boolean {
    return t.name === 'createBoard' || t.name === 'updateBoard'
}

/**
 * 看板类工具（结果卡 + 删除类）：同回合归并时**必须把删除也算进来** ——
 * 某块看板最后一步是 `deleteBoard` 时其卡片不应提升（见 `pickFinalResultCards`）。
 */
export function isBoardTool(t: ToolCallInfo): boolean {
    return isResultCardTool(t) || t.name === 'deleteBoard'
}

/**
 * 看板卡是否"成功"：**直接沿用工具结果既有标记** `ToolCallInfo.status`
 * （live `events.ts:731` / 回放 `history.ts:270` 均按 AGUI `success === false` 写 `failed`，否则 `success`）。
 * 不自行解析错误文案（task-91 追加要求）。失败/未完成的卡片一律不参与提升。
 */
export function isSucceededBoardTool(t: ToolCallInfo): boolean {
    return t.status === 'success'
}

/**
 * 看板 id（task-90 / task-91）：同一块看板的多次操作（创建→修改→再修改）据此归并。
 * **取不到时返回空串**（调用方据此把该条目排除在提升集合之外，不再退化成"同工具名+参数"键）。
 *
 * **id 字段来源（实测，不编造）**：
 * - `updateBoard` / `deleteBoard`：**参数 `id`**（后端工具定义 `crates/crab-chatagent/src/tools/widget.rs:199`（update）/`:273-278`（delete），均为必填）；
 * - `createBoard`：**参数里没有 id**（widget.rs:118-121 只有 name/description/html），
 *   id 只出现在**工具结果文本**里 —— `看板创建成功：id=<uuid>，name=…`（widget.rs:171-176）；
 *   update/delete 的结果同样带 `id=<uuid>`（widget.rs:232-236 / :292），故结果文本作为参数缺失时的兜底。
 */
export function boardIdOf(t: ToolCallInfo): string {
    const args = (t.args ?? {}) as Record<string, unknown>
    const argId = typeof args.id === 'string' ? args.id.trim() : ''
    if (argId) return argId
    const matched = /id=([0-9A-Za-z_-]{8,})/.exec(String(t.result ?? ''))
    if (matched) return matched[1]
    return ''
}

/**
 * 回合内每块看板只保留**最后一张成功的结果卡**（task-90 + task-91）：
 * - 输入 = 回合内全部看板类工具调用（`isBoardTool`，跨消息，按原始发生顺序）；
 * - **只看有真实 id 的条目**：`boardIdOf` 为空（退化键）⇒ 不参与、也不提升（task-91：id 不可知的卡显示出来没意义）；
 * - **只看成功的条目**：失败/未完成的卡不参与"最后一张"判定、也不提升（task-91 追加：
 *   例如「创建成功 → 修改失败」提升那张**成功**的；该看板只有失败卡 ⇒ 该键不提升）；
 * - 分组取最后一次出现的成功结果卡；输出顺序 = 各键首次出现（成功卡）顺序；
 * - 某看板**最终被成功删除**（该 id 最后一个动作是成功的 `deleteBoard`）⇒ 不提升其卡片；
 *   失败的删除不算"已删除"（看板仍在），仍提升最后一张成功卡；
 * - 未进入提升集合的卡片不做任何处理：仍在执行过程折叠块内照旧渲染，不删不隐藏（信息不丢）。
 */
export function pickFinalResultCards(boardTools: ToolCallInfo[]): ToolCallInfo[] {
    const lastSuccessCardByBoardId = new Map<string, ToolCallInfo>()
    const lastActionByBoardId = new Map<string, ToolCallInfo>()
    const firstSeenOrder: string[] = []
    for (const t of boardTools) {
        const boardId = boardIdOf(t)
        if (!boardId) continue
        lastActionByBoardId.set(boardId, t)
        if (!isSucceededBoardTool(t)) continue
        if (!isResultCardTool(t)) continue
        if (!lastSuccessCardByBoardId.has(boardId)) firstSeenOrder.push(boardId)
        lastSuccessCardByBoardId.set(boardId, t)
    }
    const winners: ToolCallInfo[] = []
    for (const boardId of firstSeenOrder) {
        const lastAction = lastActionByBoardId.get(boardId)
        const deleted = !!lastAction && lastAction.name === 'deleteBoard' && isSucceededBoardTool(lastAction)
        if (deleted) continue
        const lastSuccess = lastSuccessCardByBoardId.get(boardId)
        if (!lastSuccess) continue
        winners.push(lastSuccess)
    }
    return winners
}

/**
 * 单条消息是否正处于"回答进行中"：文本/思考流式输出、子智能体运行、工具真正执行、命令执行中。
 * 等待用户操作（脚本执行确认 / askUser 提问）视为暂停，不算进行中，
 * 此时执行过程区折叠、确认/提问卡固定显示在外面。
 */
export function isMessageAnswering(msg: ChatMessage): boolean {
    if (msg.streaming || msg.reasoningStreaming) return true
    if (msg.subAgent?.running) return true
    // 非脚本命令执行中（已确认，等待结果）
    if (msg.pending && msg.confirmed && !msg.result) return true
    return (msg.toolCalls ?? []).some((t) => {
        if (t.status !== 'running' && t.status !== 'detached_running') return false
        // 等待用户确认（脚本确认流）→ 不算执行中（确认卡固定显示在外面）
        if (t.confirmPending) return false
        // 权限确认：未提交/已取消不算执行中；已确认并提交 → 真正执行中
        if (t.permission) {
            return t.permission.decision === 'confirmed' && t.permission.submitted
        }
        return true
    })
}