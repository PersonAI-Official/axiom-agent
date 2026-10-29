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
    /** 所属分组 ID（空=未分组） */
    groupId: string
    /** 通知渠道 ID 列表（JSON 数组字符串，空=继承全局） */
    notifyChannelIds: string
    /** 已废弃：服务器级指标源不再参与采集（采集恒为 SSH 脚本）；字段保留仅为兼容后端返回 */
    metricSource: '' | 'ssh' | 'prometheus' | 'mixed'
    /** 已废弃：同上（Prometheus 实例标签） */
    metricInstance: string
}

/** SSH 连接测试结果 */
export interface OpsTestConnectionResult {
    ok: boolean
    latencyMs: number
    distro: string
    hostname?: string
    error?: string
}

/** 手动刷新结果（单台） */
export interface OpsRefreshResult {
    serverId: string
    ok: boolean
    error?: string
}

/** 运维仪表盘统计卡趋势（与后端 OpsOverviewTrendsVo serde camelCase 一致） */
export interface OpsOverviewTrends {
    servers: number[]
    datasources: number[]
    alerts: number[]
    reports: number[]
    findings: number[]
    onlineBucketSeconds: number
    eventBucketSeconds: number
}

/** 可观测源类型：metric（指标源）/ trace（链路源） */
export type ObsSourceKind = 'metric' | 'trace'

/** 源形态：metric 用 prometheus（原生）/ custom（业务封装）；trace 恒为 jaeger */
export type ObsSourceApiType = 'prometheus' | 'custom' | 'jaeger'

/**
 * 可观测源清单项（指标源 / 链路源，Phase 2 多源改造）。
 * 编码 `code` 在各自 kind 内唯一（大小写不敏感）；**绝不返回 token 明文**，仅 `hasToken`
 */
export interface ObsSourceVo {
    id: number
    /** 唯一编码（智能体工具与看板按它指定源） */
    code: string
    kind: ObsSourceKind
    name: string
    /** 标签（与服务器资产 tags 同风格，后端已解析为数组） */
    tags: string[]
    apiType: ObsSourceApiType
    baseUrl: string
    /** 业务封装信封路径（空 = 缺省 data） */
    seriesPath: string
    /** none / bearer（历史值 token 已并入 bearer） */
    authScheme: 'none' | 'bearer'
    hasToken: boolean
    /** 出网白名单（每行一条） */
    allowlist: string
    /** 标签发现查询（一行一个 PromQL；空 = 内置默认 up） */
    tagQueries: string
    allowIntranet: boolean
    remark: string
    createTime?: string
    updatedAt?: string
}

/**
 * 新增 / 更新可观测源入参。
 * `token` 缺省或空串 = **保持原 token 不变**（编辑时不要回填 token）
 */
export interface SaveObsSourceRequest {
    id?: number
    code: string
    kind: ObsSourceKind
    name?: string
    tags?: string[]
    apiType?: ObsSourceApiType
    baseUrl?: string
    seriesPath?: string
    authScheme?: 'none' | 'bearer'
    tagQueries?: string
    token?: string
    allowlist?: string
    allowIntranet?: boolean
    remark?: string
}

/** 已保存源连通性测试返回 */
export interface ObsSourceTestVo {
    ok: boolean
    message: string
    latencyMs: number
    statusCode: number
    seriesCount?: number
    authScheme: string
}

/** 外部指标源连通性测试返回（批量工具单项，metrics 类型） */
export interface ObsSourceTestItem {
    /** 来源类型：metrics（指标）/ tracing（链路） */
    kind: 'metrics' | 'tracing'
    /** 可选：已保存源的 id（token 留空时沿用该源 token） */
    id?: number
    url: string
    token?: string
    allowlist: string
    /** metrics: prometheus（原生）/ custom（业务封装）；tracing 不传（固定标准协议 Jaeger） */
    apiType?: 'prometheus' | 'custom' | 'jaeger'
    /** metrics 专用（业务封装）：鉴权方式 none / bearer */
    authScheme?: 'none' | 'bearer'
    /** metrics 专用（业务封装）：映射路径（序列数组点路径）；空 = 缺省 data */
    seriesPath?: string
}

/** 批量连通性测试单项结果（逐项独立，单项失败不中断批量） */
export interface ObsSourceTestItemResult {
    index: number
    kind: 'metrics' | 'tracing'
    /** 测试是否通过（tracing 以 2xx 为通过） */
    ok: boolean
    /** 成功摘要或失败原因 */
    message: string
    /** 测试耗时（毫秒） */
    elapsedMs: number
    /** tracing 的 HTTP 状态码（metrics 成功时恒 200，失败时 0） */
    statusCode: number
    /** metrics 类型返回的序列数 */
    seriesCount?: number
    /** tracing 实际鉴权 scheme：''（无鉴权）/ Bearer / Token */
    authScheme: string
}

/** 指标源探测返回（「调用一次」，响应体截断 20000 字符） */
export interface OpsMetricProbeVo {
    statusCode: number
    elapsedMs: number
    /** 实际鉴权 scheme：''（无鉴权）/ Bearer / Token（401/403 自动重试） */
    authScheme: string
    body: string
    truncated: boolean
}

/** 指标标签项：标签名 + 该标签的**全量**取值（后端不做截断） */
export interface OpsMetricLabelVo {
    name: string
    /** 该标签的全量取值（去重后，后端不做截断） */
    values: string[]
    /** 取值总数（与 values.length 一致，兼容字段；缺省回退 values.length） */
    totalValues?: number
}

/** 指标源已有标签清单（标签名 + 采样取值），供按维度过滤深钻 */
export interface OpsMetricTagsVo {
    /** 标签清单刷新时间 */
    refreshedAt: string
    /** 标签总数（与 labels.length 一致，兼容字段；缺省回退 labels.length） */
    totalLabels?: number
    labels: OpsMetricLabelVo[]
}

/** 指标序列（ad-hoc 查询结果） */
export interface OpsMetricSeries {
    /** 序列标签（按 key 排序） */
    labels: [string, string][]
    /** 采样点 [Unix 毫秒, 值] */
    points: [number, number][]
}

/** 结构化链路查询参数（高级表单手填；标准 Jaeger API） */
export interface OpsTraceSearchParams {
    /** 服务/应用名（可选，用于过滤） */
    service?: string
    /** 操作/接口名（可选） */
    operation?: string
    /** 结果状态过滤：all | error（**不支持 success**：Jaeger 的标签过滤只能正向匹配，
     *  无法表达「非 error」；传 success 后端会明确报错并给出替代） */
    state?: 'all' | 'error'
    /** 最小耗时（毫秒，可选） */
    minDurationMs?: number
    /** 返回条数（默认 15，上限 100） */
    limit?: number
    /** 回看窗口（分钟，默认 30）；startMs/endMs 齐备时不生效 */
    lookbackMinutes?: number
    /** 精确 traceId（可选，优先于其他条件） */
    traceId?: string
    /** 时间范围起点（Unix 毫秒，可选；与 endMs 齐备时优先于 lookbackMinutes） */
    startMs?: number
    /** 时间范围终点（Unix 毫秒，可选；与 startMs 齐备时优先于 lookbackMinutes） */
    endMs?: number
}

/** 链路结构化搜索返回（原始响应，前端按标准 Jaeger 响应解析） */
export interface OpsTraceSearchVo {
    raw: string
    truncated: boolean
    elapsedMs: number
    authScheme: string
    requestUrl: string
}

/** 链路服务列表返回（标准 Jaeger /api/services 提供） */
export interface OpsTraceServicesVo {
    services: string[]
    supported: boolean
    elapsedMs: number
    authScheme: string
    requestUrl: string
}

/** 服务/容器状态基线（与后端 OpsServerServicePo serde camelCase 一致） */
export interface OpsServerService {
    id: string
    serverId: string
    /** 服务名/容器名 */
    name: string
    /** 安装类型：direct 直接安装 / docker / podman */
    installType: string
    /** running / failed / stopped */
    status: string
    /** 原始状态文案（active running / Up 2 hours / Exited (0) ...） */
    statusText: string
    /** 绑定的 HTTP 探测 URL（空 = 未绑定） */
    probeUrl?: string
    firstSeenAt?: string
    lastSeenAt?: string
    lastChangeAt?: string
    createTime?: string
    updateTime?: string
}

/** 指标采样点（与后端 OpsServerMetricPo serde camelCase 一致） */
export interface OpsMetricPoint {    id: string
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
    /** 磁盘读速率 KB/s */
    diskRead: number
    /** 磁盘写速率 KB/s */
    diskWrite: number
    /** 网络延迟 ms（ping 目标均值） */
    netLatency: number
    /** 网络丢包率 % */
    netLoss: number
    /** 负载 "0.42, 0.58, 0.71" */
    loadAvg: string
    /** 系统运行时间（秒） */
    uptimeSeconds: number
    /** CPU 核心数 */
    cpuCores: number
    /** 内存总量（MB） */
    memoryTotalMb: number
    /** 磁盘总量（MB，根分区） */
    diskTotalMb: number
  physicalMemoryMb?: number
  disksJson?: string
  disks?: { device: string; mount: string; totalMb: number; usage: number }[]
    /** TCP 连接总数 */
    connections: number
    /** TCP TIME_WAIT 连接数 */
    tcpTimeWait: number
    /** 服务器配置的最大连接数（ulimit -n，0 表示不可用） */
    maxConns: number
    /** 网络最大带宽 KB/s（up 状态物理网卡速率之和，0 表示不可用） */
    maxBandwidth: number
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
    /** 恢复时间（SLA / MTTR 统计） */
    resolvedAt?: string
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

/** 上传文件信息（与后端 AgentUploadFile serde camelCase 一致） */
export interface ChatUploadFile {
    fileName: string
    /** 图片为 base64 编码（不含 data: 前缀），文本文件为原始内容 */
    fileContent: string
    /** MIME 类型，如 image/png / text/plain */
    fileType?: string
}

/** 运维会话（ops_chat_session join quest_info） */
export interface OpsChatSession {
    id: string
    title: string
    serverIds: string[]
    /** 绑定的目标数据源 id 列表 */
    datasourceIds?: string[]
    /** 任务类型（quest_info.quest_type，如「告警分析处理」；普通会话为空） */
    questType?: string
    /**
     * 会话类型（task-68 契约）：`channel` 渠道会话 / `inspection` 巡检会话 / `normal` 普通会话。
     * 可选：旧后端/旧数据可能缺该字段，前端降级为「由 id 前缀 `channel-` 推断 channel，
     * 其余按 normal」（`inspection` 无法由 id 推断 → 归入「会话」标签页）；
     * **字段到位后一律以后端字段为准**。
     */
    sessionKind?: 'channel' | 'inspection' | 'normal'
    /**
     * 是否「激活中」的渠道会话（每个联系人仅一个长期会话，当前那个为 true）。
     * 可选：缺字段一律按 false；激活中的渠道会话不可归档（后端返回 code 400）。
     */
    active?: boolean
    archived?: boolean
    createTime?: string
    updateTime?: string
}

/** 子智能体历史事件分页结果（ops_sub_agent_history，游标分页） */
export interface OpsSubAgentHistoryPage {
    /** 本页子智能体事件（按 sequence_no 正序，前端按 invocationId 聚合执行卡片） */
    events: unknown[]
    /** 下一页游标（本页最早事件的 sequence_no；无更早事件时为 null） */
    nextSeq?: number | null
    /** 是否还有更早的子智能体事件 */
    hasMore: boolean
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
    /** stderr 流内容（按台顺序拼接、不含台标；与 output 的合并视图互补） */
    stderr?: string
}

/** 控制台输出（get_console_output，对应后端 ConsoleOutputVo） */
export interface OpsConsoleOutput {
    /** RUNNING / COMPLETED / NOT_FOUND */
    status: string
    output: string
    exitCode?: number
}

/** 停止后台命令结果（stop_command，对应后端 StopCommandVo） */
export interface OpsStopCommandResult {
    success: boolean
    message: string
}

/** 审计日志查询条件（与后端 OpsAuditQueryFilter 一致） */
export interface OpsAuditQueryFilter {
    /** 匹配 command / explanation / serverName */
    keyword?: string
    risk?: string
    status?: string
    risks?: string[]
    statuses?: string[]
    serverId?: string
    /** 目标类型：server 服务器 / database 数据库 / local 本地 / all 全部（缺省仅查服务器+本地，兼容旧行为） */
    targetType?: 'server' | 'database' | 'local' | 'all'
    targetTypes?: ('server' | 'database' | 'local')[]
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

/** 告警统计（未恢复）：总数 + 已排查数（与后端 OpsAlertStatsVo serde camelCase 一致） */
export interface OpsAlertStats {
    total: number
    done: number
}

// ─── Sprint 1~3 运维增强类型 ─────────────────────────────────

/** 通知渠道（与后端 OpsNotifyChannelPo 一致） */
export interface OpsNotifyChannel {
    id: string
    name: string
    /** desktop / webhook / email / relay */
    channelType: string
    /** 渠道配置 JSON 字符串 */
    config?: string
    enabled: boolean
    rateLimitPerMin: number
    /** 静默时段 JSON 字符串 */
    silentPeriods?: string
    createTime?: string
    updateTime?: string
}

/** 创建通知渠道请求 */
export interface CreateNotifyChannelPayload {
    name: string
    channelType: string
    config?: string
    enabled?: boolean
    rateLimitPerMin?: number
    silentPeriods?: string
}

/** 更新通知渠道请求 */
export interface UpdateNotifyChannelPayload {
    id: string
    name?: string
    channelType?: string
    config?: string
    enabled?: boolean
    rateLimitPerMin?: number
    silentPeriods?: string
}

/** 报表（与后端 ReportVo 一致） */
export interface ReportVo {
    id: string
    type: string
    periodStart: string
    periodEnd: string
    data?: ReportData
    createdAt?: string
}

/** 报表数据（序列化进 data_json 的结构） */
export interface ReportData {
    overview: {
        serverTotal: number
        onlineCount: number
        onlineRate: number
        alertTotal: number
        operationTotal: number
    }
    alertTrend: Record<string, number>
    sla: Array<{
        serverId: string
        serverName: string
        availability: number
        alertCount: number
        mttrMin?: number | null
    }>
    operationHeat: {
        topCommands: Array<{ command: string; count: number }>
        topAlertServers: Array<{ serverName: string; alertCount: number }>
    }
    healthRanking?: Array<{
        serverId: string
        serverName: string
        healthScore: number
        alertCount: number
    }>
    /** 数据库指标（日报/周报/月报）：数据源概览 + 每数据源周期内关键指标（取自日聚合表） */
    databaseMetrics?: {
        datasourceTotal: number
        onlineCount: number
        alertTotal: number
        datasources: Array<{
            datasourceId: string
            name: string
            dbType: string
            database: string
            status: string
            /** 周期内无采样时为 null */
            avgQps: number | null
            maxQps: number | null
            avgTps: number | null
            maxTps: number | null
            slowQueriesMax: number | null
            connUsedPctAvg: number | null
            connUsedPctMax: number | null
            /** 未采集（-1 哨兵）时为 null */
            bufferPoolHitRatioAvg: number | null
            replLagSecMax: number | null
            deadlocksMax: number | null
            rollbackRateMax: number | null
            dataSizeMb: number | null
            alertCount: number
        }>
    }
    /** 告警分析报告（type='alert'）正文：智能体最终回答 */
    content?: string
    /** 告警分析报告（type='alert'/'db_alert'）来源告警的原始告警内容（详情接口反查附上） */
    alerts?: Array<{
        id: string
        serverId: string
        /** 服务器名 / 数据源名（db_alert 报告中 serverId 即 datasource_id，反查数据源名） */
        serverName: string
        serverIp?: string | null
        /** 数据库类型（db_alert 报告原始告警卡展示用） */
        dbType?: string | null
        /** 库名（db_alert 报告原始告警卡展示用） */
        database?: string | null
        level: string
        message: string
        resolved: number
        analyzeStatus: string
        analysis?: string | null
        createTime?: string | null
    }>
}

/** 指标序列点（小时/日聚合） */
export interface MetricSeriesPoint {
    label: string
    avg: number
    min: number
    max: number
    p95: number
    sampleCount: number
}

/** 预测结果（与后端 OpsPredictionResultPo 一致） */
export interface OpsPredictionResult {
    id: string
    serverId: string
    metric: string
    predictedAt?: string
    trend: string
    forecastDays?: number | null
    confidence: number
    detail?: string
    createTime?: string
}

/** 容量建议项 */
export interface CapacityItem {
    serverId: string
    serverName: string
    metric: string
    forecastDays: number
    trend: string
    confidence: number
    suggestion: string
}

/** 容量建议 */
export interface CapacityAdvice {
    items: CapacityItem[]
}

/** 快捷操作定义（后端 QuickAction，rename_all=camelCase） */
export interface QuickAction {
    id: string
    name: string
    icon?: string | null
    command: string
    builtin: boolean
    sortOrder: number
}

/** 快捷操作执行结果（后端 QuickActionResult） */
export interface QuickActionResult {
    actionId: string
    actionName: string
    serverId: string
    stdout: string
    stderr: string
    exitCode: number
    durationMs: number
    ok: boolean
    error?: string | null
}

/** 保存快捷操作请求（后端 SaveQuickActionRequest） */
export interface SaveQuickActionRequest {
    id?: string
    name: string
    icon?: string
    command: string
    sortOrder?: number
}

/** 服务器分组（后端 OpsServerGroupPo） */
export interface OpsServerGroup {
    id: string
    name: string
    parentId: string
    sort: number
    createTime?: string
    updateTime?: string
}

/** 分组树节点（后端 GroupTreeNode，flatten 了 group 字段） */
export interface GroupTreeNode extends OpsServerGroup {
    children: GroupTreeNode[]
    serverCount: number
}

// ─── 知识图谱 PO（与后端 ops_graph.rs VO serde camelCase 一致）───
export interface KgNode {
    id: string
    label: string
    description: string
    type: string
    attributes?: Record<string, unknown>
    sourceRef?: string
    validFrom?: string
    validTo?: string
    strength?: number
    accessCount?: number
    lastAccessedAt?: string
    createTime?: string
    updateTime?: string
}

export interface KgEdge {
    id: string
    source: string
    target: string
    label: string
}

export interface KgGraph {
    nodes: KgNode[]
    edges: KgEdge[]
}

export interface KgNeighbor {
    node: KgNode
    relationLabel: string
    direction: 'outgoing' | 'incoming'
}

export interface KgNodeDetail {
    node: KgNode
    content?: string
    neighbors: KgNeighbor[]
}

const ops = {
    serverList(keyword?: string) {
        return invokeCommand<OpsServer[]>('ops_server_list', { keyword })
    },
    /** 导出服务器资产（含 SSH 凭证明文，未脱敏），仅供导出 JSON 使用 */
    serverExport() {
        return invokeCommand<OpsServer[]>('ops_server_export')
    },
    serverAdd(payload: AddOpsServerPayload) {
        return invokeCommand<OpsServer>('ops_server_add', { req: payload })
    },
    /** 批量导入服务器（JSON 导出文件重新导入），返回成功导入数量 */
    serverImport(items: AddOpsServerPayload[]) {
        return invokeCommand<number>('ops_server_import', { items })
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
    /** 运维仪表盘统计卡趋势：在线数/数据源 60min/5min + 告警/报告/隐患 24h/2h */
    overviewTrends() {
        return invokeCommand<OpsOverviewTrends>('ops_overview_trends')
    },
    /** 可观测源清单（kind 缺省 = 全部；**不含 token 明文**，仅回显 hasToken） */
    obsSourceList(kind?: ObsSourceKind) {
        return invokeCommand<ObsSourceVo[]>('ops_obs_source_list', { kind })
    },
    /** 新增 / 保存可观测源（token 缺省或空串 = 保持原 token 不变），返回保存后的记录 */
    obsSourceSave(req: SaveObsSourceRequest) {
        return invokeCommand<ObsSourceVo>('ops_obs_source_save', { req })
    },
    obsSourceDelete(id: number) {
        return invokeCommand<null>('ops_obs_source_delete', { id })
    },
    /** 已保存源的连通性测试（就地展示 ok / message / latencyMs） */
    obsSourceTest(id: number) {
        return invokeCommand<ObsSourceTestVo>('ops_obs_source_test', { id })
    },
    /** 批量测试可观测来源连通性（未保存草稿的「测试连接」；逐项独立返回，单项失败不中断批量） */
    obsSourceTestBatch(items: ObsSourceTestItem[]) {
        return invokeCommand<ObsSourceTestItemResult[]>('ops_obs_source_test_batch', { items })
    },
    /** 按源编码刷新指标标签缓存（多源互不覆盖；结果按源就地展示） */
    metricTagsRefresh(code: string) {
        return invokeCommand<OpsMetricTagsVo>('ops_metric_tags_refresh', { code })
    },
    /** Ad-hoc 指标查询（rangeMinutes 缺省即时查询，原生/业务封装自适应；code 指定源，缺省 = 默认源） */
    metricQuery(query: string, code?: string, rangeMinutes?: number, stepSecs?: number, limit?: number) {
        return invokeCommand<OpsMetricSeries[]>('ops_metric_query', { query, code, rangeMinutes, stepSecs, limit })
    },
    /** 指标源探测「调用一次」（按表单当前值，Token 留空沿用已保存；code 指定源，缺省 = 默认源） */
    metricProbe(item: ObsSourceTestItem, query?: string, code?: string) {
        return invokeCommand<OpsMetricProbeVo>('ops_metric_probe', { item, query, code })
    },

    /** 指标源已有标签清单（标签名 + 采样取值，refresh=true 强制重新发现；code 指定源，缺省 = 默认源） */
    metricTags(refresh?: boolean, code?: string) {
        return invokeCommand<OpsMetricTagsVo>('ops_metric_tags', { refresh, code })
    },

    /** 链路结构化搜索（标准 Jaeger，仅支持标准协议；code 为**顶层**可选参数，缺省 = 默认链路源） */
    traceSearch(req: OpsTraceSearchParams, code?: string) {
        return invokeCommand<OpsTraceSearchVo>('ops_trace_search', { req, code })
    },

    /** 链路服务列表（标准 Jaeger；code 指定源，缺省 = 默认链路源） */
    traceServices(code?: string) {
        return invokeCommand<OpsTraceServicesVo>('ops_trace_services', { code })
    },
    /** 服务/容器状态基线列表（采集器周期刷新） */
    serviceList(serverId: string) {
        return invokeCommand<OpsServerService[]>('ops_service_list', { serverId })
    },
    /** 绑定/解绑服务/容器的 HTTP 探测 URL（probeUrl 传空 = 解绑） */
    serviceSetProbeUrl(id: string, probeUrl: string | null) {
        return invokeCommand<null>('ops_service_set_probe_url', { id, probeUrl })
    },
    /** 告警列表（未恢复优先；limit 指定时后端只返回前 N 条未恢复，供仪表盘「最近告警」） */
    alertList(serverId?: string, includeResolved?: boolean, limit?: number) {
        return invokeCommand<OpsAlert[]>('ops_alert_list', { serverId, includeResolved, limit })
    },
    /** 告警统计（未恢复）：总数 + 已排查数，供仪表盘统计卡（避免全量拉取） */
    alertStats(serverId?: string) {
        return invokeCommand<OpsAlertStats>('ops_alert_stats', { serverId })
    },
    /** 重新触发排查失败的告警（排查被应用重启中断等）：原 quest 重建上下文续跑，无则重建排查 */
    alertRetryAnalysis(alertId: string) {
        return invokeCommand<boolean>('ops_alert_retry_analysis', { alertId })
    },
    /** 首次进入运维模式时初始化/获取内置「运维助手」（幂等） */
    agentEnsure() {
        return invokeCommand<OpsAgentInfo>('ops_agent_ensure')
    },
    /** 运维会话列表 */
    chatSessionList() {
        return invokeCommand<OpsChatSession[]>('ops_chat_session_list')
    },
    /** 创建运维会话并绑定目标服务器/数据源 */
    chatSessionCreate(serverIds: string[], title?: string, datasourceIds?: string[]) {
        return invokeCommand<OpsChatSession>('ops_chat_session_create', { title, serverIds, datasourceIds })
    },
    /** 删除运维会话绑定（quest 与对话记录保留） */
    chatSessionDelete(id: string) {
        return invokeCommand<boolean>('ops_chat_session_delete', { id })
    },
    /** 删除某条对话消息及其后续所有对话（event_record/raw_memory/short_term_memory，并级联清理长期记忆与事件日志文件） */
    chatMessagesDelete(conversationId: string, questId: string) {
        return invokeCommand<boolean>('delete_chat_messages', { conversationId, questId })
    },
    /** 归档/恢复运维会话（归档后列表默认隐藏，数据保留） */
    chatSessionArchive(id: string, archived: boolean) {
        return invokeCommand<OpsChatSession>('ops_chat_session_archive', { id, archived })
    },
    /**
     * 重命名运维会话（用户备注名）。
     *
     * 标题是**用户资产**：渠道入站只推进 `update_time`、绝不重写 `title`，所以这里写进去的
     * 备注名会被长期保留（后端同时同步 `quest_info.name`）。返回更新后的会话 VO。
     * 空/纯空白与超长由后端逐字报错（`参数校验失败: …`），前端只做前置拦截，不改写文案。
     */
    chatSessionRename(id: string, title: string) {
        return invokeCommand<OpsChatSession>('ops_chat_session_rename', { id, title })
    },
    /** 重新绑定运维会话的目标服务器/数据源 */
    chatSessionBindServers(id: string, serverIds: string[], datasourceIds?: string[]) {
        return invokeCommand<OpsChatSession>('ops_chat_session_bind_servers', { id, serverIds, datasourceIds })
    },
    /** 按关键词搜索会话（标题模糊匹配） */
    async chatSessionSearch(keyword: string) {
        return invokeCommand<OpsChatSession[]>('ops_chat_session_search', { keyword })
    },
    /** 导出会话为 Markdown；传入 savePath 时由后端直接写入该路径并返回文件路径 */
    async chatSessionExport(id: string, savePath?: string) {
        return invokeCommand<string>('ops_chat_session_export', { id, savePath })
    },
    /** 加载运维会话历史事件（按 sequence_no 正序，仅主智能体事件；子智能体记录经 subAgentHistory 分页加载） */
    chatHistory(sessionId: string) {
        return invokeCommand<unknown[]>('ops_chat_history', { sessionId })
    },
    /** 分页加载子智能体执行记录（游标分页，events 按 sequence_no 正序） */
    subAgentHistory(sessionId: string, beforeSeq?: number, limit?: number) {
        return invokeCommand<OpsSubAgentHistoryPage>('ops_sub_agent_history', {
            sessionId,
            beforeSeq,
            limit,
        })
    },
    /** 发送运维对话消息（AGUI 事件流回推，listen 'agui-event' / 'ops_db_command_*'；modelCode/modelType 传空 = 自动选择） */
    chatSend(sessionId: string, content: string, files?: ChatUploadFile[], modelCode?: string | null, modelType?: string | null) {
        return invokeCommand<void>('ops_chat_send', { sessionId, content, files, modelCode, modelType })
    },
    /** 更新会话模型偏好（选中「自动」时传 null，后端回退读取 quest_info 偏好/全局配置） */
    questModelUpdate(id: string, modelCode: string | null, modelType: string | null) {
        return invokeCommand<boolean>('update_quest_model', { id, modelCode, modelType })
    },
    /** 停止当前运维对话运行（中断 ReAct 循环 + 解除 pending 确认） */
    chatStop(sessionId: string) {
        return invokeCommand<boolean>('ops_chat_stop', { sessionId })
    },
    /** 回答 askUser 工具提问（恢复的流继续经 listen 'agui-event' 推送，无需重新订阅；questId 即会话 ID） */
    answerAskUser(
        conversationId: string,
        answers: { toolCallId: string; answer: string }[],
        questId?: string
    ) {
        return invokeCommand<void>('answer_ask_user', { req: { conversationId, answers, questId } })
    },
    /**
     * 批量确认/拒绝工具执行权限（AGUI CUSTOM TOOL_PERMISSION_REQUEST 卡片；同批决策前端整合后
     * 一次性提交，仿 answerAskUser；questId 即会话 ID）。后端仅记录决策并立即返回，确认后的
     * 工具统一执行在后台 resume 路径完成，不阻塞在工具执行/二次确认等待上
     */
    confirmToolExecutions(req: {
        conversationId: string
        decisions: { toolCallId: string; confirmed: boolean; toolName?: string; cancelReason?: string }[]
        questId?: string
    }) {
        return invokeCommand<void>('confirm_tool_executions', { req })
    },
    /** 查询后台执行输出/退出码（finished 事件 output 缺失时补拉） */
    getExecOutput(executorId: string) {
        return invokeCommand<OpsExecOutput>('ops_get_exec_output', { executorId })
    },
    /** 轮询 localRunCommand 转后台命令的控制台输出（RUNNING/COMPLETED/NOT_FOUND） */
    getConsoleOutput(executorId: string) {
        return invokeCommand<OpsConsoleOutput>('get_console_output', { executorId })
    },
    /** 停止后台运行的命令（localRunCommand 转后台后） */
    stopCommand(executorId: string) {
        return invokeCommand<OpsStopCommandResult>('stop_command', { executorId })
    },
    /** 停止远程后台执行中的命令（remoteRunCommand 转后台后，远程发送 SIGTERM） */
    stopExecCommand(executorId: string) {
        return invokeCommand<OpsStopCommandResult>('ops_stop_exec', { executorId })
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
    // ─── 通知渠道（Sprint 1）───
    async notifyChannelList() {
        return invokeCommand<OpsNotifyChannel[]>('ops_notify_channel_list')
    },
    async notifyChannelCreate(req: CreateNotifyChannelPayload) {
        return invokeCommand<OpsNotifyChannel>('ops_notify_channel_create', { req })
    },
    async notifyChannelUpdate(req: UpdateNotifyChannelPayload) {
        return invokeCommand<OpsNotifyChannel>('ops_notify_channel_update', { req })
    },
    async notifyChannelSetEnabled(id: string, enabled: boolean) {
        return invokeCommand<boolean>('ops_notify_channel_set_enabled', { id, enabled })
    },
    async notifyChannelDelete(id: string) {
        return invokeCommand<boolean>('ops_notify_channel_delete', { id })
    },
    async notifyChannelTest(req: { channelType: string; config?: string }) {
        return invokeCommand<boolean>('ops_notify_channel_test', { req })
    },
    async serverUpdateNotifyChannels(id: string, channelIds: string[]) {
        return invokeCommand<boolean>('ops_server_update_notify_channels', { id, channelIds })
    },
    // ─── 报表（Sprint 3）───
    async reportList(reportType: string, limit?: number) {
        return invokeCommand<ReportVo[]>('ops_report_list', { reportType, limit })
    },
    async reportGet(id: string) {
        return invokeCommand<ReportVo>('ops_report_get', { id })
    },
    /** 按告警 ID 反查最新一份告警分析报告（告警详情「分析处理报告」精确跳转；未生成返回 null） */
    async reportGetByAlert(alertId: string) {
        return invokeCommand<ReportVo | null>('ops_alert_report_by_alert', { alertId })
    },
    async reportGenerate(reportType: string, date: string) {
        return invokeCommand<ReportVo>('ops_report_generate', { reportType, date })
    },
    async reportExportExcel(id: string) {
        return invokeCommand<string>('ops_report_export_excel', { id })
    },
    /** 导出告警分析报告内容为 Markdown 文件到指定路径，返回文件路径 */
    async reportExportMarkdown(id: string, savePath: string) {
        return invokeCommand<string>('ops_report_export_markdown', { id, savePath })
    },
    // ─── 预测分析（Sprint 2）───
    async metricDailySeries(serverId: string, metric: string, fromDay: string, toDay: string) {
        return invokeCommand<MetricSeriesPoint[]>('ops_metric_daily_series', { serverId, metric, fromDay, toDay })
    },
    async metricMonthlySeries(serverId: string, metric: string, fromDay: string, toDay: string) {
        return invokeCommand<MetricSeriesPoint[]>('ops_metric_monthly_series', { serverId, metric, fromDay, toDay })
    },
    async metricYearlySeries(serverId: string, metric: string, fromDay: string, toDay: string) {
        return invokeCommand<MetricSeriesPoint[]>('ops_metric_yearly_series', { serverId, metric, fromDay, toDay })
    },
    async metricAggregateNow() {
        return invokeCommand<boolean>('ops_metric_aggregate_now')
    },
    async predictionAll() {
        return invokeCommand<OpsPredictionResult[]>('ops_prediction_all')
    },
    async predictionRun() {
        return invokeCommand<boolean>('ops_prediction_run')
    },
    async analysisCapacity() {
        return invokeCommand<CapacityAdvice>('ops_analysis_capacity')
    },
    // ─── 服务器分组（Sprint 2）───
    async groupTree() {
        return invokeCommand<GroupTreeNode[]>('ops_group_tree')
    },
    async groupSave(req: { id?: string; name: string; parentId?: string; sort?: number }) {
        return invokeCommand<OpsServerGroup>('ops_group_save', { req })
    },
    async groupDelete(id: string) {
        return invokeCommand<boolean>('ops_group_delete', { id })
    },
    async serverMoveGroup(serverIds: string[], groupId: string) {
        return invokeCommand<boolean>('ops_server_move_group', { serverIds, groupId })
    },
    async dynamicRuleList(groupId: string) {
        return invokeCommand<unknown[]>('ops_dynamic_rule_list', { groupId })
    },
    async dynamicRuleSave(req: unknown) {
        return invokeCommand<unknown>('ops_dynamic_rule_save', { req })
    },
    async dynamicRuleDelete(id: string) {
        return invokeCommand<boolean>('ops_dynamic_rule_delete', { id })
    },
    async dynamicRuleRefresh(groupId: string) {
        return invokeCommand<number>('ops_dynamic_rule_refresh', { groupId })
    },
    // ─── 快捷操作面板（Sprint 1）───
    async quickActionList() {
        return invokeCommand<QuickAction[]>('ops_quick_action_list')
    },
    async quickActionSave(req: SaveQuickActionRequest) {
        return invokeCommand<QuickAction>('ops_quick_action_save', { req })
    },
    async quickActionDelete(id: string) {
        return invokeCommand<boolean>('ops_quick_action_delete', { id })
    },
    async quickActionRun(actionId: string, serverId: string) {
        return invokeCommand<QuickActionResult>('ops_quick_action_run', { actionId, serverId })
    },
    async quickDiagnose(serverId: string) {
        return invokeCommand<QuickActionResult[]>('ops_quick_diagnose', { serverId })
    },

    // ─── 知识图谱 ───
    async kgGraph(query?: string) {
        return invokeCommand<KgGraph>('ops_kg_graph', { query })
    },
    async kgNodeDetail(id: string) {
        return invokeCommand<KgNodeDetail>('ops_kg_node_detail', { id })
    },
}

export default ops
