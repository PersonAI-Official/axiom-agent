import { invokeCommand } from '@/utils/invoke'

/**
 * 中间件 / 应用管理 API（15-中间件与应用管理设计 §5）
 *
 * 设计要点：
 * - 列表是「问题清单」：每行只带一个诊断指标 + 趋势微图，按严重度排序
 * - 详情无 tab：结论 / 4 个核心信号 / 未恢复告警 / 主趋势图，其余折叠
 * - 采集口径显性化：collect（协议采集）/ probe（仅探活）/ query（外部查询）
 */

/** 采集口径 */
export type ResourceDataPlane = 'collect' | 'probe' | 'query'

/** 资源健康状态（warning 表示可访问但已越阈值） */
export type ResourceStatus = 'online' | 'warning' | 'offline' | 'unknown'

export type ResourceKind = 'middleware' | 'app'

/** 指标定义（来自后端内置 profile，前端只读） */
export interface ResourceMetricDef {
    key: string
    label: string
    unit: string
    precision: number
    /** 详情页「核心信号」卡（每个类型 ≤ 4 个） */
    pinned: boolean
    /** 列表页唯一诊断指标 */
    diagnostic: boolean
    warning?: number | null
    critical?: number | null
    /** 阈值方向：true = 越大越差（CPU/内存类），false = 越小越差（命中率类） */
    higherIsWorse?: boolean
}

/** 类型 profile */
export interface ResourceProfile {
    typeCode: string
    label: string
    kind: ResourceKind
    defaultPort: number
    dataPlane: ResourceDataPlane
    dataPlaneLabel: string
    requiresCredential: boolean
    addressHint: string
    paramsHint: string
    probePath: string
    runbook: string[]
    metrics: ResourceMetricDef[]
}

/** 列表项：页面「问题清单」的一行 */
export interface ResourceListItem {
    id: string
    kind: ResourceKind
    typeCode: string
    typeLabel: string
    name: string
    serverId: string
    serverName?: string | null
    appId: string
    appName?: string | null
    dataPlane: ResourceDataPlane
    dataPlaneLabel: string
    address: string
    /** 用户配置的探活 URL / 路径（应用类编辑回填） */
    probeUrl?: string | null
    /** 额外参数 JSON（actuator_path / path / use_tls 等） */
    paramsJson?: string
    status: ResourceStatus
    statusText: string
    /** 采集失败属于鉴权问题（补凭据即可恢复，不是网络不通） */
    needsAuth?: boolean
    installType: string
    enabled: boolean
    groupName: string
    tags: string
    lastCollectAt?: string | null
    lastProbeAt?: string | null
    diagnosticKey: string
    diagnosticLabel: string
    diagnosticUnit: string
    diagnosticValue?: number | null
    alertCount: number
    /** 列表多诊断指标（最多 3 个，按 profile 顺序；缺值的已过滤） */
    diagnostics?: ResourceDiagnostic[]
    /** 诊断指标最近采样点（时间正序，用于微图） */
    trend: number[]
    memberCount: number
}

/** 列表里的单个诊断指标 */
export interface ResourceDiagnostic {
    key: string
    label: string
    unit: string
    precision: number
    value: number
    text?: string | null
}

/** 指标当前值 */
export interface ResourceMetricValue {
    key: string
    label: string
    unit: string
    precision: number
    pinned: boolean
    value: number
    text?: string | null
}

/** 告警规则 */
export interface ResourceRule {
    id: string
    resourceId: string
    metricKey: string
    metricLabel: string
    /** gte / lte */
    op: string
    warning?: number | null
    critical?: number | null
    forSecs: number
    enabled: boolean
    notifyChannelIds: string
}

/** 采集日志（自证：采集到底做了什么） */
export interface ResourceCollectLog {
    id: string
    resourceId: string
    dataPlane: string
    command?: string | null
    status: string
    durationMs: number
    metricsCount: number
    error?: string | null
    createTime?: string | null
}

/** 依赖关系中的节点 */
export interface ResourceRelatedNode {
    id: string
    name: string
    status: string
    typeLabel: string
    /** auto = 运行期连接观测；k8s = K8s 对象引用；manual = 人工登记 */
    origin: string
    /** resource = 纳管资源；workload = K8s 工作负载（只读）；host = 主机 */
    nodeKind: string
}

/** 运维告警（沿用 ops_alert 结构，仅取页面需要的字段） */
export interface ResourceAlert {
    id: string
    serverId: string
    entityType: string
    entityId: string
    level: string
    metricKey?: string | null
    message: string
    resolved: number
    levelText?: string | null
    analyzeStatus?: string | null
    analysis?: string | null
    createTime?: string | null
    updateTime?: string | null
}

/** 资源详情 */
export interface ResourceDetail {
    resource: ResourceListItem
    profile: ResourceProfile
    rules: ResourceRule[]
    latest: ResourceMetricValue[]
    alerts: ResourceAlert[]
    collectLogs: ResourceCollectLog[]
    upstream: ResourceRelatedNode[]
    downstream: ResourceRelatedNode[]
    members: ResourceListItem[]
    host?: ResourceRelatedNode | null
    topologyAvailable: boolean
}

/** 全局依赖拓扑节点（服务器 / 资源 / 主机应用 / K8s 工作负载） */
export interface TopologyGraphNode {
    id: string
    name: string
    kind: 'server' | 'resource' | 'app' | 'workload'
    /** 副标题：主机地址 / 类型名 / Deployment · 集群 */
    sub: string
    status: string
    /** 资源 / 应用所属服务器；服务器节点为空 */
    serverId: string
    /** 细分类型：middleware / app（资源与主机进程）、workload、空（服务器） */
    subKind: string
}

/** 全局依赖拓扑边：runsOn = 部署关系，dependsOn = 依赖关系 */
export interface TopologyGraphEdge {
    from: string
    to: string
    /** auto / k8s / manual / runs_on */
    origin: string
    edgeKind: 'runs_on' | 'depends'
    fromKind: string
}

export interface TopologyGraph {
    nodes: TopologyGraphNode[]
    edges: TopologyGraphEdge[]
    message: string
}

/** 概览统计 */
export interface ResourceSummary {
    total: number
    online: number
    warning: number
    offline: number
    unknown: number
    middlewareTotal: number
    appTotal: number
}

/** 列表筛选 */
export interface ResourceFilter {
    kind?: ResourceKind | ''
    typeCode?: string
    serverId?: string
    appId?: string
    status?: ResourceStatus | ''
    keyword?: string
    enabledOnly?: boolean
}

/** 新增 / 更新请求 */
export interface ResourceUpsertPayload {
    id?: string
    kind?: ResourceKind
    typeCode: string
    name: string
    serverId?: string
    appId?: string
    dataPlane?: ResourceDataPlane
    address?: string
    /** 明文凭证（仅传输；后端加密落库，绝不回传） */
    credential?: string
    clearCredential?: boolean
    installType?: 'direct' | 'docker' | 'podman' | 'k8s'
    probeUrl?: string
    paramsJson?: string
    tags?: string
    groupName?: string
    notifyChannelIds?: string
    enabled?: boolean
}

/** 立即检测结果 */
export interface ResourceTestResult {
    ok: boolean
    statusText: string
    samples: Array<{ key: string; label: string; unit: string; value: number; text?: string | null }>
}

/** 自动发现候选 */
export interface ResourceDiscoverItem {
    typeCode: string
    typeLabel: string
    name: string
    address: string
    installType: string
    serviceRecordId: string
    serverId: string
    port: number
    /** high / medium / low */
    confidence: string
    reason: string
    managed: boolean
}

/** 批量导入结果 */
export interface ResourceImportResult {
    created: number
    skipped: number
}

/** 趋势点 */
export interface ResourceTrendPoint {
    ts: string
    value: number
}

/** 指标趋势 */
export interface ResourceTrend {
    key: string
    label: string
    unit: string
    precision: number
    points: ResourceTrendPoint[]
    avg: number
    min: number
    max: number
}

/** 趋势时间范围 */
export type ResourceTrendRange = '1h' | '6h' | '24h' | '7d' | '30d'

/** 拓扑节点 / 边 */
/** 「排查会话」上下文：新建会话时绑定承载主机并自动发送首条消息 */
export interface ResourceChatContext {
    title: string
    serverIds: string[]
    content: string
}

const resource = {
    /** 全部内置类型 profile（新增表单 / 详情页 / 规则页共用） */
    profiles() {
        return invokeCommand<ResourceProfile[]>('ops_resource_profiles')
    },
    /** 问题清单（后端已按严重度排序） */
    list(filter?: ResourceFilter) {
        return invokeCommand<ResourceListItem[]>('ops_resource_list', { filter: filter ?? null })
    },
    summary() {
        return invokeCommand<ResourceSummary>('ops_resource_summary')
    },
    get(id: string) {
        return invokeCommand<ResourceDetail>('ops_resource_get', { id })
    },
    create(payload: ResourceUpsertPayload) {
        return invokeCommand<ResourceDetail>('ops_resource_create', { payload })
    },
    update(payload: ResourceUpsertPayload) {
        return invokeCommand<ResourceDetail>('ops_resource_update', { payload })
    },
    remove(id: string) {
        return invokeCommand<null>('ops_resource_delete', { id })
    },
    setEnabled(id: string, enabled: boolean) {
        return invokeCommand<null>('ops_resource_set_enabled', { id, enabled })
    },
    /** 立即检测：真实采集一次，不落库 */
    test(id: string) {
        return invokeCommand<ResourceTestResult>('ops_resource_test', { id })
    },
    /** 测试表单里尚未保存的地址 / 凭证（编辑时改了配置也能直接测） */
    probeDraft(payload: ResourceUpsertPayload) {
        return invokeCommand<ResourceTestResult>('ops_resource_probe_draft', { payload })
    },
    discover(serverId?: string) {
        return invokeCommand<ResourceDiscoverItem[]>('ops_resource_discover', { serverId: serverId ?? null })
    },
    importItems(serverId: string, items: ResourceDiscoverItem[]) {
        return invokeCommand<ResourceImportResult>('ops_resource_import', { serverId, items })
    },
    metricTrend(resourceId: string, metricKey: string, range: ResourceTrendRange = '1h') {
        return invokeCommand<ResourceTrend>('ops_resource_metric_trend', { resourceId, metricKey, range })
    },
    rules(resourceId: string) {
        return invokeCommand<ResourceRule[]>('ops_resource_rules', { resourceId })
    },
    ruleUpdate(params: {
        ruleId: string
        warning?: number | null
        critical?: number | null
        forSecs?: number
        enabled?: boolean
        notifyChannelIds?: string
    }) {
        return invokeCommand<ResourceRule>('ops_resource_rule_update', {
            ruleId: params.ruleId,
            warning: params.warning ?? null,
            critical: params.critical ?? null,
            forSecs: params.forSecs ?? null,
            enabled: params.enabled ?? null,
            notifyChannelIds: params.notifyChannelIds ?? null,
        })
    },
    /** 重置为类型建议阈值（先删后种） */
    ruleReset(resourceId: string) {
        return invokeCommand<ResourceRule[]>('ops_resource_rule_reset', { resourceId })
    },
    collectLogs(resourceId?: string, limit?: number) {
        return invokeCommand<ResourceCollectLog[]>('ops_resource_collect_logs', {
            resourceId: resourceId ?? null,
            limit: limit ?? 50,
        })
    },
    alerts(resourceId: string) {
        return invokeCommand<ResourceAlert[]>('ops_resource_alerts', { resourceId })
    },
    /** 组装「排查会话」上下文（资源 + 承载主机 + 指标 / 阈值 / 日志 / 告警） */
    chatContext(resourceId: string) {
        return invokeCommand<ResourceChatContext>('ops_resource_chat_context', { resourceId })
    },
    /** 全局依赖拓扑（服务器 → 应用/负载 → 中间件） */
    topology() {
        return invokeCommand<TopologyGraph>('ops_resource_topology')
    },
    dependencyAdd(from: string, to: string) {
        return invokeCommand<null>('ops_resource_dependency_add', { from, to })
    },
    dependencyRemove(from: string, to: string) {
        return invokeCommand<null>('ops_resource_dependency_remove', { from, to })
    },
    /** 手动触发全量采集（页面「立即刷新」） */
    collectAll() {
        return invokeCommand<number>('ops_resource_collect_all')
    },
    /** 服务器详情「承载资源」页签 */
    serverResources(serverId: string) {
        return invokeCommand<ResourceListItem[]>('ops_server_resources', { serverId })
    },
}

export default resource