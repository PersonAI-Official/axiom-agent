import { invoke } from "@tauri-apps/api/core"
import { listen, type UnlistenFn } from "@tauri-apps/api/event"
import type {
  Server,
  ServerDetail,
  ChatSession,
  ChatMessage,
  AuditLog,
  Alert,
  MetricPoint,
  RiskLevel,
  ExecStatus,
} from "@/types"

// ---- 参数/返回契约类型 ----

export interface AddServerInput {
  name: string
  host: string
  port: number
  username: string
  password?: string
  tags: string[]
  location?: string
}

export interface TestSshInput {
  host: string
  port: number
  username: string
  password?: string
}

export interface TestSshResult {
  ok: boolean
  message: string
  distro?: string
}

export interface AuditLogFilter {
  keyword?: string
  server?: string
  risk?: RiskLevel
  status?: ExecStatus
}

export interface AppSettings {
  llmBaseUrl: string
  llmApiKey: string
  llmModel: string
  execTimeoutSecs: number
}

export interface ChatEventPayload {
  sessionId: string
  message: ChatMessage
}

// ---- 服务器 ----

export const listServers = () => invoke<Server[]>("list_servers")

export const getServerDetail = (id: string) =>
  invoke<ServerDetail>("get_server_detail", { id })

export const addServer = (input: AddServerInput) =>
  invoke<Server>("add_server", { input })

export const updateServer = (server: Server, password?: string) =>
  invoke<Server>("update_server", { server, password })

export const deleteServer = (id: string) =>
  invoke<void>("delete_server", { id })

export const testSshConnection = (input: TestSshInput) =>
  invoke<TestSshResult>("test_ssh_connection", { ...input })

export const refreshMetrics = (id?: string) =>
  invoke<Server[]>("refresh_metrics", { id })

// ---- 对话 ----

export const listChatSessions = () =>
  invoke<ChatSession[]>("list_chat_sessions")

export const createChatSession = (title: string, serverIds: string[]) =>
  invoke<ChatSession>("create_chat_session", { title, serverIds })

export const deleteChatSession = (id: string) =>
  invoke<void>("delete_chat_session", { id })

export const chatSend = (sessionId: string, text: string) =>
  invoke<void>("chat_send", { sessionId, text })

export const confirmCommand = (messageId: string) =>
  invoke<void>("confirm_command", { messageId })

export const cancelCommand = (messageId: string) =>
  invoke<void>("cancel_command", { messageId })

// ---- 审计 / 告警 / 监控 ----

export const listAuditLogs = (filter: AuditLogFilter = {}) =>
  invoke<AuditLog[]>("list_audit_logs", { ...filter })

export const listAlerts = () => invoke<Alert[]>("list_alerts")

export const getMetricSeries = () => invoke<MetricPoint[]>("get_metric_series")

// ---- 设置 ----

export const getSettings = () => invoke<AppSettings>("get_settings")

export const updateSettings = (settings: AppSettings) =>
  invoke<void>("update_settings", { settings })

// ---- 事件 ----

// 订阅后端分阶段推送的聊天消息，返回 unlisten 函数
export function onChatEvent(
  cb: (payload: ChatEventPayload) => void
): Promise<UnlistenFn> {
  return listen<ChatEventPayload>("chat-event", (e) => cb(e.payload))
}
