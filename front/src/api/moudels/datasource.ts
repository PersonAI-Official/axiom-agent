import { invokeCommand } from '@/utils/invoke'

/**
 * 数据库数据源管理 API（与后端 datasource_* 命令组对应，serde camelCase）
 * 设计文档：docs/服务器运维智能体设计文档/05-Tauri命令与前端对接.md §6.24b
 * 凭证安全：credentialEncrypted 返回前由后端脱敏置空，前端一律不回显（§6.2）
 */

/** 数据库类型（与后端 AdapterRegistry 注册一一对应） */
export type DbType = 'mysql' | 'mariadb' | 'postgresql' | 'sqlite' | 'mssql' | 'redis' | 'doris' | 'oceanbase' | 'dameng8' | 'oracle'

/** SSL 模式 */
export type DbSslMode = 'disabled' | 'prefer' | 'require' | 'verify_ca' | 'verify_full'

/** 数据源资产（与后端 OpsDatasourcePo serde camelCase 一致） */
export interface OpsDatasource {
    id: string
    name: string
    /** mysql / mariadb / postgresql / sqlite / mssql / redis */
    dbType: DbType | string
    /** 连接地址（sqlite 类型为文件路径） */
    host: string
    /** 端口（sqlite 为 0） */
    port: number
    /** 库名 / 连接参数（sqlite 填文件路径；redis 填 db 序号 0-15） */
    database: string
    username: string
    /** password / ssl_client_cert / no_auth */
    authType: string
    /** 加密后的密码/客户端证书（AES-GCM），接口返回前已脱敏置空，不回显 */
    credentialEncrypted?: string
    /** disabled / prefer / require / verify_ca / verify_full */
    sslMode: DbSslMode | string
    /** 驱动参数 JSON（charset、connectTimeout 等） */
    driverParams: string
    /** 标签，逗号分隔 */
    tags: string
    location: string
    status: 'online' | 'warning' | 'offline'
    lastConnectedAt?: string
    /** 所属分组 ID（空=未分组，复用 ops_server_group） */
    groupId: string
    createTime?: string
    updateTime?: string
}

/** 数据源导出条目（datasource_export，额外带明文凭据） */
export interface OpsDatasourceExport extends OpsDatasource {
    /** 解密后的明文凭据（解密失败或无凭据时为空字符串） */
    credential: string
}

/** 数据源连接测试结果（datasource_test_connection） */
export interface OpsDbTestConnectionResult {
    ok: boolean
    latencyMs: number
    /** 数据库版本（连接成功时由适配器探测，可选） */
    version?: string
    error?: string
}

/** 新增数据源请求 */
export interface AddDatasourcePayload {
    name: string
    dbType: string
    host: string
    port?: number
    database?: string
    username?: string
    /** password / ssl_client_cert / no_auth */
    authType?: string
    /** 明文凭证，后端 AES-GCM 加密后入库，前端不落库 */
    credential: string
    sslMode?: string
    /** 驱动参数 JSON 字符串 */
    driverParams?: string
    tags?: string[]
    location?: string
    groupId?: string
}

/** 更新数据源请求（未传 credential 时后端保留原加密凭证） */
export interface UpdateDatasourcePayload {
    id: string
    name?: string
    dbType?: string
    host?: string
    port?: number
    database?: string
    username?: string
    authType?: string
    /** 留空/不传 = 保留原凭证；填写 = 更换凭证 */
    credential?: string
    sslMode?: string
    driverParams?: string
    tags?: string[]
    location?: string
    groupId?: string
}

/**
 * 数据源指标采样点（与后端 OpsDatasourceMetricPo serde camelCase 一致，§3.3 固定列；
 * 不存在语义的列记 0，复制类无主从时记 -1）
 */
export interface OpsDatasourceMetric {
    id: string
    datasourceId: string
    /** 1 连通 / 0 失败（探测失败时其余字段为 0） */
    connected: number
    /** 探测延迟 ms */
    latencyMs: number
    // ① 连接与会话
    activeConns: number
    maxConns: number
    /** 连接使用率 % */
    connUsedPct: number
    maxUsedConns: number
    threadsRunning: number
    threadsConnected: number
    threadsCreated: number
    sleepConns: number
    abortedConns: number
    longRunningQueries: number
    longRunningTxs: number
    // ② 吞吐量与性能
    qps: number
    qpsSelect: number
    qpsInsert: number
    qpsUpdate: number
    qpsDelete: number
    qpsCommit: number
    tps: number
    slowQueries: number
    slowQueryRate: number
    selectScan: number
    fullJoinScan: number
    tmpDiskTables: number
    sortMergePasses: number
    // ③ 锁与并发
    rowLockWaits: number
    rowLockWaitUs: number
    tableLockWaits: number
    deadlocks: number
    blockingSessions: number
    // ④ 缓存效率
    bufferPoolHitRatio: number
    bufferPoolUsedPct: number
    dirtyPagePct: number
    // ⑤ 复制状态（无主从时记 -1）
    replIoRunning: number
    replSqlRunning: number
    replLagSec: number
    relayLogPending: number
    // ⑥ 空间与容量
    dataSizeMb: number
    indexSizeMb: number
    dataFreeMb: number
    logSizeMb: number
    // ⑦ 错误与异常
    connectionErrors: number
    rollbackRate: number
    openTables: number
    /** 长尾指标 JSON（各库表大小 Top、阻塞明细、Redis 专属等） */
    extraJson?: string
    createTime?: string
}

/** 手动采集刷新结果（单台，仿 OpsRefreshResult） */
export interface OpsDbRefreshResult {
    datasourceId: string
    ok: boolean
    error?: string
}

/** SQL 执行请求（datasource_exec_sql；Redis 数据源 sql 为命令文本，如 "GET key"） */
export interface ExecSqlPayload {
    datasourceId: string
    /** 目标库（可选，默认数据源登记的库） */
    database?: string
    sql: string
    /** 操作意图说明（审计/确认卡展示用） */
    intent?: string
}

/**
 * SQL 执行结果（datasource_exec_sql 同步返回，或 ops_db_command_finished 事件补充）
 * - needConfirm=true 时进入确认流：messageId 用于 datasource_sql_confirm / datasource_sql_cancel
 * - 查询类结果：columns + rows（按 opsDbQueryMaxRows 截断，truncated 标记）
 * - 写操作结果：rowsAffected
 */
export interface OpsSqlResult {
    /** success / failed / blocked / cancelled / pending */
    status: string
    /** select / insert / update / delete / ddl / redis_command / other */
    sqlType?: string
    /** safe / low / medium / high / critical */
    risk?: string
    /** 需要人工确认（达到 opsDbConfirmLevel 阈值） */
    needConfirm?: boolean
    /** 确认流消息 ID（ops_db_command_* 事件关联键） */
    messageId?: string
    /** 结果集列名 */
    columns?: string[]
    /** 结果集行（行对象数组或按列序的值数组，渲染时归一化） */
    rows?: Array<Record<string, unknown>> | unknown[][]
    /** 总行数（截断前，可选） */
    totalRows?: number
    /** 结果已按 opsDbQueryMaxRows 截断 */
    truncated?: boolean
    /** 生效的行数上限 */
    maxRows?: number
    /** 影响行数（写操作） */
    rowsAffected?: number
    /** 结果摘要 / 错误信息 */
    output?: string
    duration?: number
}

/** SQL 执行记录（与后端 OpsSqlExecRecordPo serde camelCase 一致，§3.2） */
export interface OpsSqlExecRecord {
    id: string
    sessionId?: string
    datasourceId: string
    /** 冗余数据源名，便于列表展示 */
    datasourceName: string
    database: string
    /** agent / agent-auto / agent-cron / user */
    operator: string
    /** 实际执行 SQL（截断存储，上限 64KB） */
    sqlText: string
    /** select / insert / update / delete / ddl / redis_command / other */
    sqlType: string
    /** safe / low / medium / high / critical */
    risk: string
    /** success / failed / blocked / cancelled */
    status: string
    rowsAffected?: number
    /** 结果集摘要/错误信息（截断） */
    output?: string
    duration: number
    confirmedBy?: string
    createTime?: string
    updateTime?: string
}

/** SQL 执行记录查询条件（datasource_sql_list，仿 OpsAuditQueryFilter） */
export interface OpsSqlExecQueryFilter {
    datasourceId?: string
    /** 匹配 sql_text / datasource_name */
    keyword?: string
    risk?: string
    status?: string
    page: number
    size: number
}

/** SQL 执行记录分页结果 */
export interface OpsSqlExecRecordPage {
    records: OpsSqlExecRecord[]
    total: number
}

/** 表清单项（datasource_table_list；Redis 为 SCAN 键名） */
export interface OpsTableInfo {
    name: string
    /** 注释/类型说明（可选） */
    comment?: string
    /** 行数估算（可选） */
    rowCount?: number
}

/** 表结构列（datasource_table_desc；Redis 为 TYPE 结果） */
export interface OpsColumnInfo {
    name: string
    type: string
    nullable?: boolean
    /** 主键等键标识（可选） */
    key?: string
    defaultValue?: string
    comment?: string
}

// ─── ops_db_command_* 事件 payload（§10.5，仿 ops_command_*）───

/** ops_db_command_pending：SQL 待人工确认
 *（live 推送为 DbConfirmManager.register 的精简字段；
 *  agent 工具链路持久化到 event_record 的回放版本另带 database/sqlType/explanation/intent/tool） */
export interface OpsDbCommandPendingPayload {
    messageId: string
    datasourceId: string
    datasourceName?: string
    database?: string
    sql: string
    /** safe / low / medium / high / critical */
    risk?: string
    sqlType?: string
    explanation?: string
    /** 操作意图说明（agent 工具链路携带） */
    intent?: string
    /** 执行方式说明（auto / confirm 等） */
    execStrategy?: string
}

/** ops_db_command_confirmed / ops_db_command_cancelled */
export interface OpsDbCommandResolvedPayload {
    messageId: string
    reason?: string
}

/** ops_db_command_finished：SQL 执行终态 */
export interface OpsDbCommandFinishedPayload {
    messageId: string
    datasourceId?: string
    /** success / failed / cancelled */
    status: string
    output?: string
    rowsAffected?: number
    duration?: number
}

/** 主密钥状态（datasource_master_key_status，§6.2：检查 {data_dir}/secret.key 是否存在） */
export interface OpsMasterKeyStatus {
    initialized: boolean
}

/** 指标聚合序列点（datasource_metric_agg_series，与后端 MetricSeriesPoint 一致） */
export interface OpsMetricAggPoint {
    /** 粒度标签（hourly 为小时时间串，day 为日期串） */
    label: string
    avg: number
    min: number
    max: number
    p95: number
    sampleCount: number
}

const datasource = {
    /** 数据源列表（credentialEncrypted 返回前已脱敏置空） */
    list(keyword?: string) {
        return invokeCommand<OpsDatasource[]>('datasource_list', { keyword })
    },
    /** 新增数据源（凭证加密入库，后台自动连接测试回写 status） */
    add(payload: AddDatasourcePayload) {
        return invokeCommand<OpsDatasource>('datasource_add', { req: payload })
    },
    /**
     * 导出全部数据源（含明文凭据 credential，解密失败/无凭据时为空串）。
     * 安全边界由调用方处理：导出文件含明文密码，需妥善保管。
     */
    export() {
        return invokeCommand<OpsDatasourceExport[]>('datasource_export')
    },
    /** 更新（credential 留空/不传 = 保留原加密凭证） */
    update(payload: UpdateDatasourcePayload) {
        return invokeCommand<OpsDatasource>('datasource_update', { req: payload })
    },
    /** 删除（清理连接池/指标/关联隐患/在途待确认单，保留执行记录） */
    remove(id: string) {
        return invokeCommand<boolean>('datasource_delete', { id })
    },
    /** 连接测试（返回 ok/latencyMs/error） */
    testConnection(id: string) {
        return invokeCommand<OpsDbTestConnectionResult>('datasource_test_connection', { id })
    },
    /**
     * SQL 执行：只读/低危直跑，中危/高危走确认流（needConfirm=true + ops_db_command_pending 事件）；
     * Redis 数据源为命令模式（同接口，风险分级走命令关键字）
     */
    execSql(payload: ExecSqlPayload) {
        return invokeCommand<OpsSqlResult>('datasource_exec_sql', { req: payload })
    },
    /** 确认执行待确认 SQL（仿 ops_chat_confirm） */
    sqlConfirm(messageId: string) {
        return invokeCommand<boolean>('datasource_sql_confirm', { messageId })
    },
    /** 取消待确认 SQL（可选携带取消原因） */
    sqlCancel(messageId: string, reason?: string) {
        return invokeCommand<boolean>('datasource_sql_cancel', { messageId, reason })
    },
    /** SQL 执行记录分页查询（仿 ops_audit_list） */
    sqlList(filter: OpsSqlExecQueryFilter) {
        return invokeCommand<OpsSqlExecRecordPage>('datasource_sql_list', { filter })
    },
    /** 表清单（供 SQL 控制台与对话使用；Redis 为 SCAN 键清单） */
    tableList(datasourceId: string) {
        return invokeCommand<OpsTableInfo[]>('datasource_table_list', { datasourceId })
    },
    /** 表结构（Redis 为键 TYPE 信息） */
    tableDesc(datasourceId: string, table: string) {
        return invokeCommand<OpsColumnInfo[]>('datasource_table_desc', { datasourceId, table })
    },
    /** 手动触发单台（id 提供时）或全部数据源立即采集一次 */
    refresh(id?: string) {
        return invokeCommand<OpsDbRefreshResult[]>('datasource_refresh', { id })
    },
    /** 每个数据源最新一条采样（列表页/仪表盘水位展示） */
    metricLatest() {
        return invokeCommand<OpsDatasourceMetric[]>('datasource_metric_latest')
    },
    /** 指定数据源近 N 分钟指标序列（默认 60） */
    metricSeries(datasourceId: string, minutes?: number) {
        return invokeCommand<OpsDatasourceMetric[]>('datasource_metric_series', { datasourceId, minutes })
    },
    /**
     * 指定数据源某指标的小时/日聚合序列（§4.4，仿 ops_metric_daily_series）。
     * level = 'hourly' 查小时聚合（from/to 为 'YYYY-MM-DD HH:MM:SS'），
     * 'day'（默认）查日聚合（from/to 为 'YYYY-MM-DD'）；metric 为 §3.3 指标列名（snake_case，如 qps）
     */
    metricAggSeries(datasourceId: string, metric: string, level: 'hourly' | 'day', from: string, to: string) {
        return invokeCommand<OpsMetricAggPoint[]>('datasource_metric_agg_series', { datasourceId, metric, level, from, to })
    },
    /** 主密钥状态（是否已初始化 {data_dir}/secret.key，§6.2） */
    masterKeyStatus() {
        return invokeCommand<OpsMasterKeyStatus>('datasource_master_key_status')
    },
    /** 重置主密钥（重置后所有加密凭证失效，需重新录入各数据源凭证） */
    resetMasterKey() {
        return invokeCommand<boolean>('datasource_reset_master_key')
    },
}

export default datasource
