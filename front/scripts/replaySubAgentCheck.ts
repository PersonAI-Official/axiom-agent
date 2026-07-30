/**
 * 子智能体事件归属验证脚本：读取原始 chatEvent 日志（每行一个 AGUI 事件 JSON），
 * 分别以 live / replay 模式灌入 aguiStore，检查 SubAgentCard 是否进入时间线。
 *
 * 构建运行（在 front/ 目录下）：
 *   node_modules/.bin/esbuild scripts/replaySubAgentCheck.ts --bundle --platform=node \
 *     --format=esm --alias:@=./src --outfile=node_modules/.cache/replaySubAgentCheck.mjs
 *   node node_modules/.cache/replaySubAgentCheck.mjs <events.log> [live|replay|both]
 */
import * as fs from 'node:fs'
import { applyAguiEvent, createAguiSessionStore, buildTimelineItems } from '@/utils/aguiStore'
import { normalizeStreamEnvelope } from '@/utils/aguiChat'

const runMode = (records: any[], isReplay: boolean) => {
    const store = createAguiSessionStore()
    let dropped = 0
    for (const record of records) {
        const ev = normalizeStreamEnvelope({ type: record?.type, content: record })
        if (!ev) {
            dropped += 1
            continue
        }
        applyAguiEvent(store as any, ev as any, { isReplay })
    }

    const timeline = buildTimelineItems(store as any) as any[]
    const kinds: Record<string, number> = {}
    for (const item of timeline) {
        kinds[item.kind] = (kinds[item.kind] ?? 0) + 1
    }

    console.log(`\n===== 模式: ${isReplay ? '历史回放(isReplay)' : '实时(live)'} =====`)
    console.log(`事件: ${records.length}, 无法识别: ${dropped}`)
    console.log(`timeline items: ${timeline.length} ${JSON.stringify(kinds)}`)

    const subAgents = Object.values((store as any).subAgents ?? {}) as any[]
    for (const sa of subAgents) {
        console.log(`subAgent ${sa.subAgentId} runId=${sa.runId} status=${sa.status} ` +
            `msgs=${sa.messageOrder.length} reasoning=${sa.reasoningOrder.length} tools=${sa.toolOrder.length} children=${sa.childrenOrder.length}`)
    }
    const subItems = timeline.filter(i => i.kind === 'sub_agent')
    console.log(`timeline 中的 sub_agent 条目: ${subItems.length}`)
    for (const item of subItems) {
        console.log(`  -> id=${item.subAgent?.subAgentId} runId=${item.runId} matchedRun=${(store as any).runs[item.runId] ? 'yes' : 'NO'}`)
    }
}

const main = () => {
    const file = process.argv[2]
    const mode = process.argv[3] ?? 'both'
    if (!file) {
        console.error('用法: node replaySubAgentCheck.mjs <events.log> [live|replay|both]')
        process.exit(1)
    }
    const records = fs.readFileSync(file, 'utf8')
        .split(/\r?\n/)
        .filter(l => l.trim())
        .map(l => JSON.parse(l))
    console.log(`读取 ${records.length} 条事件: ${file}`)
    if (mode === 'live' || mode === 'both') runMode(records, false)
    if (mode === 'replay' || mode === 'both') runMode(records, true)
}

main()
