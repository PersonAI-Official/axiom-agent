/**
 * Mock Invoke 处理器
 *
 * 拦截 invokeCommand / invokeRaw 调用，根据 command 名称返回对应的静态数据。
 * 仅当 VITE_MOCK === 'true' 时生效。
 * 仅保留纯运维应用仍使用的命令：认证 / 系统配置 / 定时任务 / 服务器运维。
 */

import * as mock from './mockData'
import { mockKnowledgeGraph } from '../views/ops/mock'

/** 模拟异步延迟（ms），让 UI 有加载感 */
const MOCK_DELAY = 150

function delay<T>(data: T): Promise<T> {
    return new Promise((resolve) => setTimeout(() => resolve(data), MOCK_DELAY))
}

/** 生成唯一 ID */
function uid(prefix = 'mock'): string {
    return `${prefix}-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`
}

/** ms 时间戳 → UTC "YYYY-MM-DD HH:MM:SS"（与后端 createTime 格式一致） */
function mockUtcTime(ms: number): string {
    const d = new Date(ms)
    const pad = (n: number) => String(n).padStart(2, '0')
    return `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())} ${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}:${pad(d.getUTCSeconds())}`
}

/**
 * 根据 command 名称路由到对应的 mock 数据
 * 返回值为 Rust 端 Res<T>.data（invokeCommand 直接使用的部分）
 */
export async function handleMockCommand<T = unknown>(
    command: string,
    args?: Record<string, unknown>
): Promise<T> {

    console.log('[Mock]', command, args)

    switch (command) {
    // ---- 认证 ----
    case 'get_server_auth_status':
        return delay(mock.mockServerAuthStatus as unknown as T)
    case 'get_token_status':
        return delay(mock.mockTokenStatus as unknown as T)
    case 'create_auth_session':
        return delay({ sessionId: uid('session'), status: 'pending', loginUrl: '' } as unknown as T)
    case 'get_auth_session':
        return delay({ sessionId: args?.sessionId, status: 'pending', loginUrl: '' } as unknown as T)
    case 'cancel_auth_session':
        return delay(true as unknown as T)
    case 'save_auth_result':
        return delay(true as unknown as T)
    case 'logout_server_auth':
        return delay(true as unknown as T)
    case 'get_account_info':
        return delay(mock.mockAccountInfo as unknown as T)

        // ---- 系统配置 ----
    case 'get_initialized_status':
        return delay(true as unknown as T)
    case 'get_system_id':
        return delay('mock-system-id' as unknown as T)
    case 'get_config_list':
        return delay(mock.mockConfigList as unknown as T)
    case 'update_system_config':
        return delay(true as unknown as T)
    case 'update_model_config':
        return delay(true as unknown as T)
    case 'update_embedding_config':
        return delay(args?.config || {} as unknown as T)
    case 'get_chat_models':
        return delay(mock.mockChatModels as unknown as T)
    case 'get_embedding_vendors':
        return delay(mock.mockEmbeddingVendors as unknown as T)

        // ---- 定时任务 ----
    case 'list_schedule_tasks':
        return delay([] as unknown as T)
    case 'page_schedule_tasks':
        return delay({ records: [], total: 0, page: 1, size: 10 } as unknown as T)
    case 'get_schedule_task_by_id':
        return delay(null as unknown as T)
    case 'create_schedule_task':
        return delay(uid('schedule') as unknown as T)
    case 'update_schedule_task':
        return delay(true as unknown as T)
    case 'delete_schedule_task':
        return delay(true as unknown as T)

        // ---- 服务器运维模式 ----
    case 'ops_server_list':
        return delay([] as unknown as T)
    case 'ops_server_add': {
        const req = (args?.req || {}) as Record<string, unknown>
        return delay({
            id: uid('srv'),
            name: req.name || '',
            host: req.host || '',
            port: req.port || 22,
            username: req.username || '',
            authType: req.authType || 'password',
            distro: '',
            tags: Array.isArray(req.tags) ? (req.tags as string[]).join(',') : '',
            location: req.location || '',
            status: 'offline',
        } as unknown as T)
    }
    case 'ops_server_update': {
        const req = (args?.req || {}) as Record<string, unknown>
        return delay({ ...req, distro: '', tags: '', status: 'offline' } as unknown as T)
    }
    case 'ops_server_delete':
        return delay(true as unknown as T)
    case 'ops_server_test_connection':
        return delay({ ok: true, latencyMs: 12, distro: 'Ubuntu 22.04 LTS' } as unknown as T)
    case 'ops_server_refresh': {
        const id = args?.id as string | undefined
        const items = id ? [id] : ['srv-01', 'srv-02']
        return delay(items.map((serverId) => ({ serverId, ok: true })) as unknown as T)
    }
    case 'ops_metric_series': {
        const serverId = (args?.serverId as string) || 'srv-01'
        const points = Array.from({ length: 12 }).map((_, i) => {
            const base = 30 + Math.sin(i / 2) * 14
            const d = new Date(Date.now() - (11 - i) * 5 * 60_000)
            const pad = (n: number) => String(n).padStart(2, '0')
            return {
                id: `mock-metric-${i}`,
                serverId,
                cpu: Math.round(base + (i % 3) * 4),
                memory: Math.round(50 + Math.cos(i / 3) * 12 + (i % 2) * 3),
                disk: 62,
                netIn: Math.round(15 + Math.sin(i / 1.5) * 22),
                netOut: Math.round(10 + Math.cos(i / 2) * 8),
                loadAvg: '0.42, 0.58, 0.71',
                createTime: `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())} ${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}:${pad(d.getUTCSeconds())}`,
            }
        })
        return delay(points as unknown as T)
    }
    case 'ops_metric_latest':
        return delay([] as unknown as T)
    case 'ops_alert_list': {
        const now = Date.now()
        const pad = (n: number) => String(n).padStart(2, '0')
        const fmt = (ms: number) => {
            const d = new Date(ms)
            return `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())} ${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}:${pad(d.getUTCSeconds())}`
        }
        const items = [
            { id: 'mock-alert-1', serverId: 'srv-02', level: 'critical', message: '内存使用率 91% 超过阈值 85%', resolved: 0, analyzeStatus: 'pending', updateTime: fmt(now - 600_000) },
            { id: 'mock-alert-2', serverId: 'srv-06', level: 'warning', message: '磁盘使用率 88% 超过阈值 85%', resolved: 0, analyzeStatus: 'pending', updateTime: fmt(now - 1800_000) },
        ].filter((a) => !args?.serverId || a.serverId === args.serverId)
        return delay(items as unknown as T)
    }
    case 'ops_agent_ensure':
        return delay({ id: 'ops-assistant', name: '运维助手' } as unknown as T)
    case 'ops_chat_session_list':
        return delay([] as unknown as T)
    case 'ops_chat_session_create':
        return delay({
            id: uid('ops-session'),
            title: (args?.title as string) || '新会话',
            serverIds: (args?.serverIds as string[]) || [],
        } as unknown as T)
    case 'ops_chat_session_delete':
        return delay(true as unknown as T)
    case 'ops_chat_session_archive':
        return delay({
            id: args?.id,
            title: '新会话',
            serverIds: [],
            archived: (args?.archived as boolean) ?? false,
            isFavorite: false,
        } as unknown as T)
    case 'ops_chat_session_bind_servers':
        return delay({
            id: args?.id,
            title: '新会话',
            serverIds: (args?.serverIds as string[]) || [],
        } as unknown as T)
    case 'ops_chat_session_search':
        return delay([] as unknown as T)
    case 'ops_session_set_favorite':
        return delay(true as unknown as T)
    case 'ops_chat_session_export':
        return delay('# 新会话\n\n> 消息记录请于应用内查看\n' as unknown as T)
    case 'ops_chat_send':
        return delay(null as unknown as T)
    case 'ops_chat_confirm':
    case 'ops_chat_cancel':
        return delay(true as unknown as T)
    case 'ops_get_exec_output':
        return delay({
            executorId: args?.executorId || '',
            status: 'completed',
            output: '',
            exitCode: 0,
        } as unknown as T)
    case 'ops_audit_list': {
        const { mockAuditLogs } = await import('@/views/ops/mock')
        const filter = (args?.filter || {}) as {
            keyword?: string
            risk?: string
            status?: string
            serverId?: string
            page?: number
            size?: number
        }
        const k = (filter.keyword || '').trim().toLowerCase()
        const matched = mockAuditLogs
            .filter(
                (l) =>
                    !k ||
            l.command.toLowerCase().includes(k) ||
            l.explanation.toLowerCase().includes(k) ||
            l.server.toLowerCase().includes(k)
            )
            .filter((l) => !filter.risk || l.risk === filter.risk)
            .filter((l) => !filter.status || l.status === filter.status)
            .filter(
                (l) =>
                    !filter.serverId ||
            l.server.toLowerCase().includes(String(filter.serverId).toLowerCase())
            )
            .map((l) => ({
                id: l.id,
                sessionId: null,
                serverId: filter.serverId || 'srv-mock',
                serverName: l.server,
                operator: 'agent',
                intent: l.explanation,
                explanation: l.explanation,
                command: l.command,
                risk: l.risk,
                status: l.status,
                output: null,
                exitCode: l.exitCode ?? null,
                duration: l.duration,
                confirmedBy: null,
                createTime: mockUtcTime(l.ts),
                updateTime: mockUtcTime(l.ts),
            }))
        const page = filter.page || 1
        const size = filter.size || 20
        return delay({
            records: matched.slice((page - 1) * size, page * size),
            total: matched.length,
        } as unknown as T)
    }
    case 'ops_backup_list': {
        const { mockBackupEntries } = await import('@/views/ops/mock')
        const items = mockBackupEntries
            .filter((e) => !args?.serverId || e.serverId === args.serverId)
            .filter((e) => !args?.filePath || e.filePath.includes(String(args.filePath)))
            .map((e) => ({
                fileUuid: e.id,
                serverId: e.serverId,
                serverName: e.server,
                filePath: e.filePath,
                changeType: e.changeType,
                modifyCount: e.modifyCount,
                firstBackupTime: mockUtcTime(e.lastBackupTime),
                lastBackupTime: mockUtcTime(e.lastBackupTime),
            }))
        return delay(items as unknown as T)
    }
    case 'ops_backup_content': {
        const { mockBackupEntries } = await import('@/views/ops/mock')
        const e = mockBackupEntries.find((x) => x.id === args?.fileUuid)
        return delay((e?.content || '') as unknown as T)
    }
    case 'ops_backup_restore':
        return delay(true as unknown as T)
    case 'ops_gateway_status':
        return delay({
            onlineServers: 2,
            totalServers: 3,
            lastSampleTime: mockUtcTime(Date.now()),
        } as unknown as T)

        // ---- 知识图谱 ----
    case 'ops_kg_graph': {
        // 前端 mock → 后端 KgGraph 格式（properties → attributes）
        const nodes = mockKnowledgeGraph.nodes.map((n) => ({
            id: n.id,
            label: n.label,
            description: n.description,
            type: n.type,
            attributes: n.properties?.reduce(
                (acc, p) => { acc[p.key] = p.value; return acc },
                {} as Record<string, unknown>,
            ),
            createTime: mockUtcTime(Date.now() - Math.random() * 86400000),
            updateTime: mockUtcTime(Date.now()),
        }))
        const edges = mockKnowledgeGraph.edges.map((e, i) => ({
            id: `edge-${i}`,
            source: e.source,
            target: e.target,
            label: e.label ?? e.type,
        }))
        return delay({ nodes, edges } as unknown as T)
    }
    case 'ops_kg_node_detail': {
        const id = args?.id as string
        const node = mockKnowledgeGraph.nodes.find((n) => n.id === id)
        if (!node) return delay(null as unknown as T)
        const neighbors = mockKnowledgeGraph.edges
            .filter((e) => e.source === id || e.target === id)
            .map((e) => {
                const otherId = e.source === id ? e.target : e.source
                const other = mockKnowledgeGraph.nodes.find((n) => n.id === otherId)
                return other
                    ? {
                        node: {
                            id: other.id,
                            label: other.label,
                            description: other.description,
                            type: other.type,
                            attributes: other.properties?.reduce(
                                (acc, p) => { acc[p.key] = p.value; return acc },
                                {} as Record<string, unknown>,
                            ),
                        },
                        relationLabel: e.label ?? e.type,
                        direction: e.source === id ? 'outgoing' : 'incoming',
                    }
                    : null
            })
            .filter(Boolean)
        return delay({
            node: {
                id: node.id,
                label: node.label,
                description: node.description,
                type: node.type,
                attributes: node.properties?.reduce(
                    (acc, p) => { acc[p.key] = p.value; return acc },
                    {} as Record<string, unknown>,
                ),
            },
            content: `${node.description}\n\n这是 ${node.label} 的完整排查记录全文（mock 数据）。`,
            neighbors,
        } as unknown as T)
    }

        // ---- 兜底 ----
    default:

        console.warn('[Mock] 未处理的命令:', command)
        return delay(null as unknown as T)
    }
}

/**
 * Mock 版 invokeRaw，返回完整的 Res<T> 结构
 */
export async function handleMockRaw<T = unknown>(
    command: string,
    args?: Record<string, unknown>
): Promise<{ code: number; msg: string; data: T | null }> {
    const data = await handleMockCommand<T>(command, args)
    return { code: 200, msg: 'success', data }
}
