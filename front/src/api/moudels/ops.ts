import { invokeCommand } from '@/utils/invoke'

/** 运维服务器资产（与后端 OpsServerPo serde camelCase 一致） */
export interface OpsServer {
    id: string
    name: string
    host: string
    port: number
    username: string
    authType: string
    /** SSH 凭证直存后端 ops_server.credential，接口返回前已脱敏置空 */
    credential?: string
    distro: string
    /** 标签，逗号分隔 */
    tags: string
    location: string
    status: 'online' | 'warning' | 'offline'
    lastConnectedAt?: string
    createTime?: string
    updateTime?: string
}

/** SSH 连接测试结果 */
export interface OpsTestConnectionResult {
    ok: boolean
    latencyMs: number
    distro: string
    error?: string
}

/** 手动刷新结果（单台） */
export interface OpsRefreshResult {
    serverId: string
    ok: boolean
    error?: string
}

/** 指标采样点（与后端 OpsServerMetricPo serde camelCase 一致） */
export interface OpsMetricPoint {
    id: string
    serverId: string
    /** CPU 使用率 % */
    cpu: number
    /** 内存使用率 % */
    memory: number
    /** 磁盘使用率 %（根分区） */
    disk: number
    /** 网络入速率 KB/s */
    netIn: number
    /** 网络出速率 KB/s */
    netOut: number
    /** 负载 "0.42, 0.58, 0.71" */
    loadAvg: string
    createTime?: string
}

/** 告警（与后端 OpsAlertPo serde camelCase 一致） */
export interface OpsAlert {
    id: string
    serverId: string
    level: 'critical' | 'warning' | 'info'
    message: string
    /** 0 未恢复 / 1 已恢复 */
    resolved: number
    /** pending / analyzing / done / failed / skipped */
    analyzeStatus: string
    /** 智能体排查结论（阶段 5 联动排查回写） */
    analysis?: string
    createTime?: string
    updateTime?: string
}

export interface AddOpsServerPayload {
    name: string
    host: string
    port?: number
    username: string
    /** password / privateKey */
    authType: string
    credential: string
    tags?: string[]
    location?: string
}

export interface UpdateOpsServerPayload {
    id: string
    name?: string
    host?: string
    port?: number
    username?: string
    authType?: string
    credential?: string
    tags?: string[]
    location?: string
}

/** 运维会话（ops_chat_session join quest_info） */
export interface OpsChatSession {
    id: string
    title: string
    serverIds: string[]
    archived?: boolean
    createTime?: string
    updateTime?: string
}

/** 内置「运维助手」智能体信息 */
export interface OpsAgentInfo {
    id: string
    name: string
}

/** 后台执行输出（ops_command_finished output 缺失时补拉） */
export interface OpsExecOutput {
    executorId: string
    /** pending / running / completed / failed / blocked / cancelled */
    status: string
    output: string
    exitCode?: number
}

/** 审计日志查询条件（与后端 OpsAuditQueryFilter 一致） */
export interface OpsAuditQueryFilter {
    /** 匹配 command / explanation / serverName */
    keyword?: string
    risk?: string
    status?: string
    serverId?: string
    startTime?: string
    endTime?: string
    page: number
    size: number
}

/** 审计日志记录（与后端 OpsAuditLogPo serde camelCase 一致） */
export interface OpsAuditLog {
    id: string
    sessionId?: string
    serverId: string
    serverName: string
    operator: string
    intent: string
    explanation?: string
    command: string
    risk: string
    status: string
    output?: string
    exitCode?: number
    duration: number
    confirmedBy?: string
    createTime?: string
    updateTime?: string
}

/** 审计日志分页结果 */
export interface OpsAuditLogPage {
    records: OpsAuditLog[]
    total: number
}

/** 远程备份条目（与后端 OpsRemoteBackupEntryVo 一致） */
export interface OpsRemoteBackupEntry {
    fileUuid: string
    serverId: string
    serverName?: string
    filePath: string
    /** added / modified / deleted */
    changeType: string
    modifyCount: number
    firstBackupTime: string
    lastBackupTime: string
}

/** 网关状态卡（在线数 = online + warning，warning 仍可连接） */
export interface OpsGatewayStatus {
    onlineServers: number
    totalServers: number
    lastSampleTime?: string
}

const ops = {
    serverList(keyword?: string) {
        return invokeCommand<OpsServer[]>('ops_server_list', { keyword })
    },
    serverAdd(payload: AddOpsServerPayload) {
        return invokeCommand<OpsServer>('ops_server_add', { req: payload })
    },
    serverUpdate(payload: UpdateOpsServerPayload) {
        return invokeCommand<OpsServer>('ops_server_update', { req: payload })
    },
    serverDelete(id: string) {
        return invokeCommand<boolean>('ops_server_delete', { id })
    },
    serverTestConnection(id: string) {
        return invokeCommand<OpsTestConnectionResult>('ops_server_test_connection', { id })
    },
    /** 手动触发单台（id 提供时）或全部立即采集一次 */
    serverRefresh(id?: string) {
        return invokeCommand<OpsRefreshResult[]>('ops_server_refresh', { id })
    },
    /** 指定服务器近 N 分钟指标序列（默认 60） */
    metricSeries(serverId: string, minutes?: number) {
        return invokeCommand<OpsMetricPoint[]>('ops_metric_series', { serverId, minutes })
    },
    /** 每台服务器最新一条采样 */
    metricLatest() {
        return invokeCommand<OpsMetricPoint[]>('ops_metric_latest')
    },
    /** 告警列表（未恢复优先） */
    alertList(serverId?: string, includeResolved?: boolean) {
        return invokeCommand<OpsAlert[]>('ops_alert_list', { serverId, includeResolved })
    },
    /** 首次进入运维模式时初始化/获取内置「运维助手」（幂等） */
    agentEnsure() {
        return invokeCommand<OpsAgentInfo>('ops_agent_ensure')
    },
    /** 运维会话列表 */
    chatSessionList() {
        return invokeCommand<OpsChatSession[]>('ops_chat_session_list')
    },
    /** 创建运维会话并绑定目标服务器 */
    chatSessionCreate(serverIds: string[], title?: string) {
        return invokeCommand<OpsChatSession>('ops_chat_session_create', { title, serverIds })
    },
    /** 删除运维会话绑定（quest 与对话记录保留） */
    chatSessionDelete(id: string) {
        return invokeCommand<boolean>('ops_chat_session_delete', { id })
    },
    /** 归档/恢复运维会话（归档后列表默认隐藏，数据保留） */
    chatSessionArchive(id: string, archived: boolean) {
        return invokeCommand<OpsChatSession>('ops_chat_session_archive', { id, archived })
    },
    /** 重新绑定运维会话的目标服务器 */
    chatSessionBindServers(id: string, serverIds: string[]) {
        return invokeCommand<OpsChatSession>('ops_chat_session_bind_servers', { id, serverIds })
    },
    /** 发送运维对话消息（AGUI 事件流回推，listen 'agui-event' / 'ops_command_*'） */
    chatSend(sessionId: string, content: string) {
        return invokeCommand<void>('ops_chat_send', { sessionId, content })
    },
    /** 确认执行待确认命令 */
    chatConfirm(messageId: string) {
        return invokeCommand<boolean>('ops_chat_confirm', { messageId })
    },
    /** 取消待确认命令（可选携带取消原因，透传给 AI） */
    chatCancel(messageId: string, reason?: string) {
        return invokeCommand<boolean>('ops_chat_cancel', { messageId, reason })
    },
    /** 停止当前运维对话运行（中断 ReAct 循环 + 解除 pending 确认） */
    chatStop(sessionId: string) {
        return invokeCommand<boolean>('ops_chat_stop', { sessionId })
    },
    /** 查询后台执行输出/退出码（finished 事件 output 缺失时补拉） */
    getExecOutput(executorId: string) {
        return invokeCommand<OpsExecOutput>('ops_get_exec_output', { executorId })
    },
    /** 审计日志分页查询（kw/risk/status 变更时前端防抖调用） */
    auditList(filter: OpsAuditQueryFilter) {
        return invokeCommand<OpsAuditLogPage>('ops_audit_list', { filter })
    },
    /** 远程备份列表 */
    backupList(serverId?: string, filePath?: string) {
        return invokeCommand<OpsRemoteBackupEntry[]>('ops_backup_list', { serverId, filePath })
    },
    /** 远程备份版本内容（version: old / new） */
    backupContent(fileUuid: string, version: 'old' | 'new') {
        return invokeCommand<string>('ops_backup_content', { fileUuid, version })
    },
    /** 页面直连恢复（跳过对话确认流；恢复前自动再备份当前内容） */
    backupRestore(fileUuid: string, version: 'old' | 'new', intent?: string) {
        return invokeCommand<boolean>('ops_backup_restore', { fileUuid, version, intent })
    },
    /** 网关状态卡：在线数/总数 + 最近采样时间 */
    gatewayStatus() {
        return invokeCommand<OpsGatewayStatus>('ops_gateway_status')
    },
}

export default ops
