/**
 * AGUI 事件回放验证脚本（node 运行，esbuild 打包）
 *
 * 用法:
 *   node .replay.cjs <events.jsonl> [live|replay|both]
 *
 * 输入: dump_event_record_test 导出的 JSONL（每行含 payload 字段的 event_record 记录）
 * 验证: 将事件流按“实时”(isReplay=false) 与“历史回放”(isReplay=true) 两种方式
 *       应用到 createAguiSessionStore，输出最终 store 中主智能体消息/错误/时间线摘要，
 *       用于判断前端是否能解析出最终回答。
 */
import * as fs from 'node:fs'
import { applyAguiEvent, createAguiSessionStore, buildTimelineItems } from '@/utils/aguiStore'
import { normalizeStreamEnvelope } from '@/utils/aguiChat'

interface DumpRow {
    eventType: string
    agentType: string
    payload: string | null
    sequenceNo: number
    createTime: string | null
}

const preview = (s: string | undefined | null, n = 60) => {
    if (!s) return ''
    const t = s.replace(/\s+/g, ' ').trim()
    return t.length > n ? `${t.slice(0, n)}…` : t
}

const runMode = (rows: DumpRow[], isReplay: boolean) => {
    const store = createAguiSessionStore()
    let applied = 0
    let dropped = 0
    for (const row of rows) {
        if (!row.payload) {
            dropped += 1
            continue
        }
        let record: any
        try {
            record = JSON.parse(row.payload)
        } catch {
            dropped += 1
            continue
        }
        const frame = { type: typeof record?.type === 'string' ? record.type : undefined, content: record }
        const ev = normalizeStreamEnvelope(frame)
        if (!ev) {
            dropped += 1
            continue
        }
        applyAguiEvent(store as any, ev as any, { isReplay })
        applied += 1
    }

    const runs = Object.values((store as any).runs) as any[]
    const messages = Object.values((store as any).messages) as any[]
    const subAgents = Object.values((store as any).subAgents ?? {}) as any[]
    const timeline = buildTimelineItems(store as any) as any[]

    console.log(`\n===== 模式: ${isReplay ? '历史回放(isReplay)' : '实时(live)'} =====`)
    console.log(`事件: 应用 ${applied}, 丢弃 ${dropped}`)
    console.log(`runs: ${runs.length}`)
    for (const r of runs) {
        console.log(`  run ${r.id} status=${r.status} phase=${r.phase} err=${preview(r.errorMessage, 80)}`)
    }
    console.log(`主智能体 messages: ${messages.length}`)
    for (const m of messages) {
        console.log(`  [${m.role}] status=${m.status} len=${(m.content ?? '').length} content=${preview(m.content)}`)
    }
    console.log(`子智能体: ${subAgents.length}`)
    for (const sa of subAgents) {
        const saMsgs = Object.values(sa.messages ?? {}) as any[]
        console.log(`  sub ${sa.name ?? sa.id} status=${sa.status} msgs=${saMsgs.length}`)
        for (const m of saMsgs) {
            console.log(`    [${m.role}] len=${(m.content ?? '').length} content=${preview(m.content)}`)
        }
    }
    const kinds: Record<string, number> = {}
    for (const item of timeline) {
        kinds[item.kind] = (kinds[item.kind] ?? 0) + 1
    }
    console.log(`timeline items: ${timeline.length} ${JSON.stringify(kinds)}`)
    const assistantItems = timeline.filter((i) => i.kind === 'assistant')
    for (const a of assistantItems) {
        console.log(`  assistant item: len=${(a.message?.content ?? '').length} content=${preview(a.message?.content)}`)
    }
    const errorItems = timeline.filter((i) => i.kind === 'error')
    for (const e of errorItems) {
        console.log(`  error item: ${preview(e.message ?? e.content, 100)}`)
    }
}

const main = () => {
    const file = process.argv[2]
    const mode = process.argv[3] ?? 'both'
    if (!file) {
        console.error('用法: node .replay.cjs <events.jsonl> [live|replay|both]')
        process.exit(1)
    }
    const rows: DumpRow[] = fs
        .readFileSync(file, 'utf8')
        .split(/\r?\n/)
        .filter((l) => l.trim())
        .map((l) => JSON.parse(l))

    console.log(`读取 ${rows.length} 条事件记录: ${file}`)
    if (mode === 'live' || mode === 'both') runMode(rows, false)
    if (mode === 'replay' || mode === 'both') runMode(rows, true)
}

main()
