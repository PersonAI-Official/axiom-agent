/**
 * 回放冒烟测试：将真实日志转换的 mock 事件逐条灌入 aguiStore，
 * 验证前端 store 能正确归班子智能体事件（渲染的数据来源）。
 *
 * 构建运行（在 front/ 目录下）：
 *   node_modules/.bin/esbuild scripts/replaySmokeTest.ts --bundle --platform=node \
 *     --format=esm --alias:@=./src --outfile=node_modules/.cache/replaySmokeTest.mjs
 *   node node_modules/.cache/replaySmokeTest.mjs
 */
import { applyAguiEvent, createAguiSessionStore, buildTimelineItems } from '@/utils/aguiStore'
import { normalizeStreamEnvelope } from '@/utils/aguiChat'
import { realLogEvents } from '@/mock/conversations/realLog'

const store = createAguiSessionStore()
let dropped = 0

for (const record of realLogEvents) {
    const event = normalizeStreamEnvelope({ type: record.type, content: record })
    if (!event) {
        dropped += 1
        continue
    }
    applyAguiEvent(store, event, { isReplay: true })
}

console.log('=== 回放结果 ===')
console.log('总事件:', realLogEvents.length, '无法识别:', dropped)
console.log('runs:', Object.keys(store.runs))
console.log('runOrder:', store.runOrder)
console.log('主会话 messages:', Object.keys(store.messages).length)
console.log('主会话 reasoning:', Object.keys(store.reasoning).length)

console.log('\n=== 子智能体 ===')
console.log('subAgentOrder:', store.subAgentOrder)
for (const [key, sub] of Object.entries(store.subAgents) as any[]) {
    console.log(`\n[${key}] name=${sub.subAgentName} status=${sub.status}`)
    console.log('  messages:', sub.messageOrder.map((id: string) => ({
        id,
        status: sub.messages[id]?.status,
        contentLen: (sub.messages[id]?.content ?? '').length,
        preview: (sub.messages[id]?.content ?? '').slice(0, 60),
    })))
    console.log('  reasoning:', sub.reasoningOrder.map((id: string) => ({
        id,
        status: sub.reasoning[id]?.status,
        contentLen: (sub.reasoning[id]?.content ?? '').length,
    })))
    console.log('  tools:', sub.toolOrder)
}

console.log('\n=== 运行状态 ===')
for (const [runId, run] of Object.entries(store.runs) as any[]) {
    console.log(`run ${runId}: status=${run.status} error=${run.errorMessage ?? '(无)'}`)
}

console.log('\n=== 时间线 ===')
const timeline = buildTimelineItems(store as any) as any[]
const kinds: Record<string, number> = {}
for (const item of timeline) {
    kinds[item.kind] = (kinds[item.kind] ?? 0) + 1
}
console.log(`timeline items: ${timeline.length} ${JSON.stringify(kinds)}`)
for (const item of timeline.filter(i => i.kind === 'sub_agent')) {
    console.log(`  sub_agent: ${item.subAgent?.subAgentId} runId=${item.runId} status=${item.subAgent?.status} ` +
        `reasoning=${item.subAgent?.reasoningOrder?.length} tools=${item.subAgent?.toolOrder?.length} msgs=${item.subAgent?.messageOrder?.length}`)
}
