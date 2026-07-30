/**
 * 将后端落盘的 AGUI 事件日志（snake_case JSON Lines）转换为前端 mock 会话数据（camelCase）。
 *
 * 用法：
 *   node scripts/convertAguiLog.mjs <log文件路径> [输出文件路径]
 *
 * 示例：
 *   node scripts/convertAguiLog.mjs ../target/debug/data/chatEvent/xxx/yyy.log src/mock/conversations/realLog.ts
 */
import { readFileSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'

const [, , logPath, outPath = 'src/mock/conversations/realLog.ts'] = process.argv

if (!logPath) {
    console.error('用法: node scripts/convertAguiLog.mjs <log文件路径> [输出文件路径]')
    process.exit(1)
}

const snakeToCamel = (key) => key.replace(/_([a-z])/g, (_, ch) => ch.toUpperCase())

const convertValue = (value) => {
    if (Array.isArray(value)) {
        return value.map(convertValue)
    }
    if (value && typeof value === 'object') {
        const result = {}
        for (const [key, val] of Object.entries(value)) {
            result[snakeToCamel(key)] = convertValue(val)
        }
        return result
    }
    return value
}

const lines = readFileSync(resolve(logPath), 'utf-8')
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean)

const events = []
const seen = new Set()
let dupCount = 0

for (const line of lines) {
    const raw = JSON.parse(line)
    // 日志中存在完全相同的重复事件（如 RUN_ERROR 写了两遍），去重
    if (seen.has(line)) {
        dupCount += 1
        continue
    }
    seen.add(line)
    const event = convertValue(raw)
    // 保留事件原始 conversationId：子智能体事件的 conversationId 与主会话不同，
    // 前端 aguiStore 已支持按当前活跃 run 归属子智能体事件，无需再统一改写
    events.push(event)
}

const varName = 'realLogEvents'
const output = `// ============================================================
// 会话：真实 AGUI 日志回放（由 convertAguiLog.mjs 生成）
// 来源日志：${logPath}
// 事件数：${events.length}（去除重复 ${dupCount} 条）
// 注意：本文件由脚本生成，请勿手工编辑；更新日志后重新生成即可
// 生成后请执行 node_modules/.bin/eslint src/mock/conversations/realLog.ts --fix 统一引号风格
// ============================================================
export const ${varName}: any[] = ${JSON.stringify(events, null, 4)}
`

writeFileSync(resolve(outPath), output, 'utf-8')
console.log(`已生成 ${outPath}：${events.length} 条事件（去除重复 ${dupCount} 条）`)
