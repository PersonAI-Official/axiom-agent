// 服务器状态
export type ServerStatus = "online" | "offline" | "warning"

// 风险分级
export type RiskLevel = "readonly" | "low" | "high" | "forbidden"

// 执行结果状态
export type ExecStatus = "success" | "failed" | "blocked" | "pending"

// 服务器资产
export interface Server {
  id: string
  name: string
  host: string
  port: number
  username: string
  status: ServerStatus
  distro: string
  tags: string[]
  cpu: number // 占比 %
  memory: number // 占比 %
  disk: number // 占比 %
  uptime: string
  location: string
  ip: string
}

// 服务器详情扩展
export interface ServerDetail extends Server {
  services: { name: string; status: "running" | "stopped"; uptime: string }[]
  recentOps: { ts: number; action: string; user: string }[]
}

// 对话消息
export interface ChatCommand {
  text: string
  risk: RiskLevel
  intent: string
  explanation: string
  impact?: string
}

export interface ChatResult {
  output: string
  exitCode: number
  duration: number // ms
  status: ExecStatus
}

export interface ChatMessage {
  id: string
  role: "user" | "agent"
  content: string
  command?: ChatCommand
  result?: ChatResult
  pending?: boolean
  ts: number
}

// 会话
export interface ChatSession {
  id: string
  title: string
  serverIds: string[]
  messages: ChatMessage[]
  updatedAt: number
}

// 审计记录
export interface AuditLog {
  id: string
  ts: number
  user: string
  server: string
  command: string
  risk: RiskLevel
  status: ExecStatus
  duration: number
  exitCode?: number
}

// 告警
export interface Alert {
  id: string
  ts: number
  level: "critical" | "warning" | "info"
  server: string
  message: string
}

// 监控序列点
export interface MetricPoint {
  t: string
  cpu: number
  memory: number
  net: number
}

// 快捷指令模板
export interface QuickTemplate {
  id: string
  label: string
  prompt: string
  risk: RiskLevel
}
