import { defineStore } from "pinia"
import { ref, computed } from "vue"
import type { ChatMessage, ChatSession, ChatCommand, RiskLevel } from "@/types"
import { mockChatSessions } from "@/mock"
import { isDesktop } from "@/api/env"
import {
  listChatSessions,
  createChatSession,
  deleteChatSession,
  chatSend,
  confirmCommand as ipcConfirmCommand,
  cancelCommand as ipcCancelCommand,
  onChatEvent,
} from "@/api"

// Tauri 桌面环境走 IPC，纯浏览器（yarn dev）走本地 mock 规则引擎
const desktop = isDesktop()

// ---- 简易 mock 意图匹配引擎（仅浏览器模式使用） ----
interface Rule {
  match: string[]
  intent: string
  command: string
  risk: RiskLevel
  explanation: string
  impact?: string
  output: string
  exitCode: number
  duration: number
  summary: string
}

const rules: Rule[] = [
  {
    match: ["磁盘", "disk", "df", "空间"],
    intent: "磁盘诊断",
    command: "df -h && du -sh /var/* 2>/dev/null | sort -h | tail -5",
    risk: "readonly",
    explanation: "采集各分区使用率并定位 /var 下占用最大的目录。",
    impact: "仅读取，不修改任何文件。",
    output:
      "Filesystem      Size  Used Avail Use% Mounted on\n/dev/vda1        99G   71G   24G  71% /\ntmpfs            16G     0   16G  0% /dev/shm\n4.2G\t/var/log\n2.1G\t/var/lib/postgresql\n980M\t/var/cache",
    exitCode: 0,
    duration: 740,
    summary: "根分区使用 71%，其中 /var/log 占用 4.2G 最多。建议清理旧日志。",
  },
  {
    match: ["内存", "memory", "free", "ram"],
    intent: "内存诊断",
    command: "free -h && echo --- && ps aux --sort=-%mem | head -6",
    risk: "readonly",
    explanation: "采集内存概况与占用最高的进程。",
    output:
      "              total        used        free      shared  buff/cache   available\nMem:           31Gi        28Gi       1.2Gi       0.5Gi       1.8Gi       1.5Gi\nSwap:          4.0G       2.1G       1.9G\n---\nUSER       %MEM  COMMAND\npostgres    34.2  postgres\npgbouncer    6.1  pgbouncer\nnode_expo    1.2  node_exporter",
    exitCode: 0,
    duration: 612,
    summary: "内存使用 88%，Swap 2.1G，postgres 进程占 34%。建议排查长查询。",
  },
  {
    match: ["重启", "nginx", "reload", "restart"],
    intent: "服务管理",
    command: "systemctl reload nginx",
    risk: "high",
    explanation: "平滑重载 nginx 配置，不会中断现有连接。",
    impact: "配置错误可能导致 nginx 退出，建议先 nginx -t 校验。",
    output: "Warning: Reload n…\n→ Reloading nginx configuration: nginx.",
    exitCode: 0,
    duration: 980,
    summary: "nginx 已平滑重载，配置生效。",
  },
  {
    match: ["慢", "slow", "日志", "log"],
    intent: "日志诊断",
    command: "tail -n 50 /var/log/postgresql/pg-slow.log",
    risk: "readonly",
    explanation: "读取 PostgreSQL 慢查询日志最近 50 行。",
    output:
      "2026-07-28 10:22 LOG:  duration 4821.234 ms  statement: SELECT * FROM orders WHERE …\n2026-07-28 10:31 LOG:  duration 3120.112 ms  statement: UPDATE inventory SET …",
    exitCode: 0,
    duration: 210,
    summary: "发现 2 条慢查询，最长 4.8s。建议对 orders 表增加索引。",
  },
  {
    match: ["rm", "删除", "清理", "delete"],
    intent: "清理操作",
    command: "rm -rf /var/log/*.old",
    risk: "high",
    explanation: "删除 /var/log 下的 .old 归档日志以释放空间。",
    impact: "删除后不可恢复，建议确认匹配范围。",
    output: "removed '/var/log/syslog.4.old' … 共清理 1.2G",
    exitCode: 0,
    duration: 1240,
    summary: "已清理 1.2G 旧日志文件。",
  },
  {
    match: ["进程", "top", "cpu", "ps"],
    intent: "进程诊断",
    command: "ps aux --sort=-%cpu | head -8",
    risk: "readonly",
    explanation: "按 CPU 占用降序列出前 8 进程。",
    output:
      "USER       %CPU  COMMAND\npostgres    98.2  postgres: checkpointer\njava        44.1  java -jar app.jar\nnginx       12.4  nginx: worker",
    exitCode: 0,
    duration: 180,
    summary: "postgres checkpointer 占用 CPU 98%，建议排查写入压力。",
  },
]

function matchRule(input: string): Rule {
  const lower = input.toLowerCase()
  const hit = rules.find((r) => r.match.some((k) => lower.includes(k)))
  if (hit) return hit
  // 兜底：返回只读诊断
  return {
    match: [],
    intent: "通用诊断",
    command: "uptime && echo --- && systemctl --failed",
    risk: "readonly",
    explanation: "采集运行时长与失败服务概览。",
    output: " 10:33:51 up 42 days,  6:12,  2 users,  load average: 0.42, 0.58, 0.71\n---\n 0 loaded units listed.",
    exitCode: 0,
    duration: 240,
    summary: "系统负载正常，无失败服务。",
  }
}

function delay(ms: number) {
  return new Promise<void>((r) => setTimeout(r, ms))
}

// chat-event 监听只注册一次（store 为单例，防 HMR 重复绑定）
let chatEventBound = false

export const useChatStore = defineStore("chat", () => {
  const sessions = ref<ChatSession[]>(
    desktop ? [] : [...mockChatSessions]
  )
  const currentId = ref<string>(desktop ? "" : sessions.value[0]?.id ?? "")

  const current = computed(
    () => sessions.value.find((s) => s.id === currentId.value) ?? sessions.value[0]
  )

  async function load() {
    if (!desktop) return
    sessions.value = await listChatSessions()
    if (!currentId.value) currentId.value = sessions.value[0]?.id ?? ""
  }
  load().catch(() => {})

  // 后端分阶段推送：同一 message.id 跨阶段稳定，按 sessionId + message.id upsert
  // 仅桌面环境注册（浏览器 mock 无事件源）
  if (desktop && !chatEventBound) {
    chatEventBound = true
    onChatEvent(({ sessionId, message }) => {
      const s = sessions.value.find((x) => x.id === sessionId)
      if (!s) return
      const i = s.messages.findIndex((m) => m.id === message.id)
      if (i >= 0) s.messages[i] = message
      else s.messages.push(message)
      s.updatedAt = Date.now()
    }).catch(() => {
      chatEventBound = false
    })
  }

  async function newSession(serverIds: string[], title: string) {
    if (!desktop) {
      const s: ChatSession = {
        id: "s-" + Date.now(),
        title: title || "新会话",
        serverIds,
        messages: [],
        updatedAt: Date.now(),
      }
      sessions.value.unshift(s)
      currentId.value = s.id
      return s
    }
    const s = await createChatSession(title || "新会话", serverIds)
    sessions.value.unshift(s)
    currentId.value = s.id
    return s
  }

  function select(id: string) {
    currentId.value = id
  }

  let seq = 1000
  function uid() {
    return "m" + ++seq
  }

  // 浏览器 mock：规则引擎 + 模拟延迟的多阶段响应
  async function mockSend(text: string) {
    const session = current.value
    if (!session) return
    session.messages.push({
      id: uid(),
      role: "user",
      content: text,
      ts: Date.now(),
    })
    session.updatedAt = Date.now()

    // 阶段1：意图+命令生成
    const rule = matchRule(text)
    const cmd: ChatCommand = {
      text: rule.command,
      risk: rule.risk,
      intent: rule.intent,
      explanation: rule.explanation,
      impact: rule.impact,
    }
    const agentMsg: ChatMessage = {
      id: uid(),
      role: "agent",
      content: `已识别意图：${rule.intent}。${rule.explanation}`,
      command: cmd,
      pending: true,
      ts: Date.now(),
    }
    session.messages.push(agentMsg)

    // 模拟延迟：自动执行（只读/低风险自动；高风险需用户确认，这里仍自动推进用于演示）
    await delay(700)
    agentMsg.pending = false
    agentMsg.result = {
      output: rule.output,
      exitCode: rule.exitCode,
      duration: rule.duration,
      status: rule.exitCode === 0 ? "success" : "failed",
    }
    session.messages.push({
      id: uid(),
      role: "agent",
      content: rule.summary,
      ts: Date.now(),
    })
    session.updatedAt = Date.now()
  }

  // 桌面：乐观插入用户消息后调 IPC，agent 消息由 chat-event 推送
  async function send(text: string) {
    if (!desktop) return mockSend(text)
    const session = current.value
    if (!session) return
    session.messages.push({
      id: uid(),
      role: "user",
      content: text,
      ts: Date.now(),
    })
    session.updatedAt = Date.now()
    await chatSend(session.id, text)
  }

  async function removeSession(id: string) {
    if (desktop) await deleteChatSession(id)
    sessions.value = sessions.value.filter((s) => s.id !== id)
    if (currentId.value === id) {
      currentId.value = sessions.value[0]?.id ?? ""
    }
  }

  async function confirmCommand(messageId: string) {
    if (!desktop) return
    await ipcConfirmCommand(messageId)
  }

  async function cancelCommand(messageId: string) {
    if (!desktop) return
    await ipcCancelCommand(messageId)
  }

  return {
    sessions,
    currentId,
    current,
    newSession,
    select,
    send,
    removeSession,
    confirmCommand,
    cancelCommand,
  }
})
