/**
 * 「看板 HTTP 请求头白名单」（system_config.widgetHttpHeaderAllowlist）的逐行解析与校验。
 *
 * 契约（与后端 task-39 一致）：
 * - 每行一个请求头名，**大小写不敏感**；空行与 `#` 开头的注释行忽略（与后端解析一致）；
 * - 头名须为 RFC 7230 token（`[A-Za-z0-9!#$%&'*+.^_`|~-]`），不含 `:`、空格、换行；
 * - 生效放行集合 = 内置三头（`authorization` / `content-type` / `accept`）∪ 登记名单（**追加放行**，
 *   大小写不敏感；空清单 = 只有内置三头）——不在集合内的头名由后端明确拒绝并报错；
 * - **非法行必须阻止保存**（不允许静默过滤后提交），重复头名只提示去重（不阻止）。
 */

/** RFC 7230 token（请求头名）：字母/数字与 !#$%&'*+.^_`|~-，天然排除冒号/空格/换行 */
const HEADER_NAME_PATTERN = /^[A-Za-z0-9!#$%&'*+.^_`|~-]+$/

export interface HeaderAllowlistIssue {
    /** 行号（1 起，按原文行序） */
    line: number
    /** 该行内容（已 trim） */
    text: string
    /** error = 非法头名（阻止保存）；warn = 重复头名（仅提示） */
    level: 'error' | 'warn'
    reason: string
}

/** 逐行解析：空行与 `#` 注释行忽略（与后端 `parse_header_allowlist` 同解析）；非法头名给 error，重复头名（大小写不敏感）给 warn */
export function inspectHeaderAllowlist(raw: string): HeaderAllowlistIssue[] {
    const issues: HeaderAllowlistIssue[] = []
    const seen = new Map<string, number>()
    raw.split('\n').forEach((line, index) => {
        const name = line.trim()
        // 后端解析会跳过空行与 `#` 开头的注释行：这里同样跳过，避免把后端接受的配置判成非法
        if (!name || name.startsWith('#')) return
        const lineNo = index + 1
        if (!HEADER_NAME_PATTERN.test(name)) {
            issues.push({
                line: lineNo,
                text: name,
                level: 'error',
                reason: name.includes(':')
                    ? '请求头名不含冒号与取值（只填头名，如 x-vendor-project）'
                    : '请求头名只能是 RFC 7230 token（字母/数字与 !#$%&\'*+.^_`|~-），不含空格、冒号、换行',
            })
            return
        }
        const lower = name.toLowerCase()
        const first = seen.get(lower)
        if (first !== undefined) {
            issues.push({ line: lineNo, text: name, level: 'warn', reason: `与第 ${first} 行重复（头名大小写不敏感），可删掉一行` })
            return
        }
        seen.set(lower, lineNo)
    })
    return issues
}

/** 保存前拦截：存在非法头名时返回可展示文案（含行号），否则 null */
export function headerAllowlistBlockingError(raw: string): string | null {
    const first = inspectHeaderAllowlist(raw).find((issue) => issue.level === 'error')
    if (!first) return null
    return `看板 HTTP 请求头白名单第 ${first.line} 行「${first.text}」非法：${first.reason}`
}

/**
 * 保存时规范化：逐行去首尾空白、丢空行（保留原顺序与大小写）。
 * 只做无害空白清理——非法行一律由 `headerAllowlistBlockingError` 拦下，不做静默过滤。
 */
export function normalizeHeaderAllowlist(raw: string): string {
    return raw
        .split('\n')
        .map((line) => line.trim())
        .filter(Boolean)
        .join('\n')
}