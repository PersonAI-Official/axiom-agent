import type { ChatAnnotation } from '@/utils/chatAnnotations'

// 服务器状态
export type ServerStatus = "online" | "offline" | "warning"

// 风险分级（五级，对应 无风险/低/中/高/非常危险）
export type RiskLevel = "safe" | "low" | "medium" | "high" | "critical"

// 执行结果状态
export type ExecStatus = "success" | "failed" | "blocked" | "cancelled" | "pending"

// 执行方式（由审计 status + confirmedBy 派生）
export type ExecStrategy = "auto" | "confirm" | "cancel"

// 服务器资产
export interface Server {
  id: string
  name: string
  host: string
  port: number
  username: string
  /** 认证方式（后端原值：password / private_key / plugin，编辑回显用） */
  authType?: string
  status: ServerStatus
  distro: string
  tags: string[]
  cpu: number // 占比 %
  memory: number // 占比 %
  disk: number // 占比 %
  /** 网络入速率 KB/s（最新采样） */
  netIn: number
  /** 网络出速率 KB/s（最新采样） */
  netOut: number
  /** 磁盘读速率 KB/s（最新采样） */
  diskRead: number
  /** 磁盘写速率 KB/s（最新采样） */
  diskWrite: number
  /** 系统运行时间（秒）；0 表示无数据 */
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
  /** 最大连接数（ulimit -n，0=不可用） */
  maxConns: number
  /** 网络最大带宽 KB/s（0=不可用） */
  maxBandwidth: number
  uptime: string
  location: string
  ip: string
  /** 所属分组 ID（空=未分组） */
  groupId: string
  /** 通知渠道 ID 列表（JSON 数组字符串，空=继承全局配置） */
  notifyChannelIds: string
  /** 已废弃：服务器级指标源不参与采集（采集恒为 SSH 脚本）；字段保留仅为兼容后端返回 */
  metricSource: '' | 'ssh' | 'prometheus' | 'mixed'
  /** 已废弃：同上（Prometheus 实例标签） */
  metricInstance: string
}

// 服务器详情扩展
export interface ServerDetail extends Server {
  services: { id: string; name: string; status: "running" | "stopped" | "failed"; uptime: string; probeUrl?: string }[]
  /** 容器（docker / podman 采集） */
  containers: { id: string; name: string; runtime: string; status: "running" | "stopped" | "failed"; statusText: string; probeUrl?: string }[]
  recentOps: { ts: number; action: string; user: string }[]
  /** 近 60 分钟指标序列（阶段 3 起为真实采样数据） */
  metrics?: MetricPoint[]
}

// 对话消息
export interface ChatCommand {
  text: string
  risk: RiskLevel
  intent: string
  explanation: string
  impact?: string
  /** 目标数据源/服务器名称（ops_db_command_pending 事件携带） */
  serverNames?: string[]
  /** 确认流消息 ID（datasource_sql_confirm/cancel 路由用） */
  messageId?: string
}

export interface ChatResult {
  output: string
  exitCode?: number
  duration?: number // ms
  status: ExecStatus
}

// 工具调用状态（AGUI TOOL_CALL_* 事件聚合；detached_running = localRunCommand 超时/异步转后台，可轮询输出）
export type ToolCallStatus = "running" | "success" | "failed" | "detached_running"

/** askUser 工具提问信息（TOOL_CALL_END.result 解析 + ASK_USER_ANSWERED 回执聚合） */
export interface AskUserInfo {
  question: string
  reason?: string
  options: string[]
  selectMode: "single" | "multi"
  /** 该次运行/会话的 AGUI conversationId（answer_ask_user 恢复上下文用，历史回放同样可恢复） */
  conversationId?: string
  /** 已回答（ASK_USER_ANSWERED 回执或提交成功乐观标记） */
  answered: boolean
  /** 已提交后端（批提交成功或 ASK_USER_ANSWERED 回执）；后续同 conversationId 新批次不再重复提交 */
  submitted?: boolean
  /** 用户答案回显文本 */
  answerText?: string
}

/** 工具权限确认信息（CUSTOM TOOL_PERMISSION_REQUEST 请求 + TOOL_PERMISSION_RESOLVED 回执聚合） */
export interface ToolPermissionInfo {
  /** 该次运行的 AGUI conversationId（confirm_tool_executions 恢复上下文用，历史回放同样保留） */
  conversationId: string
  toolName: string
  /** 补充后的工具参数（localRunCommand 含 commandContent/scriptDesc/riskLevel/riskLevelDesc） */
  args?: unknown
  /** 格式化后的参数 JSON 字符串（渲染用） */
  argsText?: string
  /** 决策状态：pending 待确认 / confirmed 已确认 / cancelled 已拒绝 */
  decision: 'pending' | 'confirmed' | 'cancelled'
  /** 决策是否已提交到后端（同批待确认工具全部决策后才统一提交；提交前已确认卡片显示"等待同批"） */
  submitted?: boolean
  /** 拒绝原因（decision=cancelled 时展示） */
  cancelReason?: string
}

/** offerFileDownload 工具的文件下载信息（TOOL_CALL_END.result 解析，成功时存在） */
export interface FileDownloadInfo {
  /** 文件名（含扩展名） */
  name: string
  /** 文件大小（字节） */
  size: number
  /** 文件绝对路径（下载按钮据此由后端复制保存） */
  path: string
  /** 扩展名（小写，无扩展名为空串） */
  extension: string
}

// 工具调用信息（对应后端 crab-chatagent protocol.rs 的 TOOL_CALL_* 事件）
export interface ToolCallInfo {
  id: string // toolCallId
  name: string // toolCallName
  /** 原始参数（已脱敏 credential/password/privateKey） */
  args?: unknown
  /** 格式化后的参数 JSON 字符串（渲染用） */
  argsText?: string
  /** TOOL_CALL_END.result */
  result?: string
  status: ToolCallStatus
  /** TOOL_CALL_CHUNK delta 累积的流式输出（END 之前展示） */
  stream?: string
  /** askUser 工具提问卡片数据（仅 askUser 工具存在） */
  askUser?: AskUserInfo
  /** offerFileDownload 工具文件下载卡片数据（仅成功调用的 offerFileDownload 存在） */
  fileDownload?: FileDownloadInfo
  /** 工具权限确认卡片数据（仅需用户确认的工具存在；确认后工具才真正执行） */
  permission?: ToolPermissionInfo
  /** 后台执行 ID（localRunCommand 超时/asyncRun 转后台、remoteRunCommand 受理 VO，均从 END result 解析；get_console_output/stop_command 轮询用） */
  executorId?: string
  /** 数据源 SQL 确认流信息（execSql 确认卡合并到本工具条目；无 execSql 工具卡时走消息级 command） */
  command?: ChatCommand
  /** 数据源 SQL 确认流：等待用户确认中 */
  confirmPending?: boolean
  /** 数据源 SQL 确认流终态结果（取消/完成，覆盖工具 END 状态与最终输出展示） */
  confirmResult?: ChatResult
  /** TOOL_CALL_END 到达时间（耗时展示用；detached_running 轮询结束后刷新） */
  finishedAt?: number
  ts: number
}

/** 用户消息附件（文件/图片上传展示用） */
export interface ChatAttachment {
  name: string
  type: string
  isImage: boolean
  /** 图片缩略图 data URL（仅图片） */
  url?: string
  /** 文件大小（字节） */
  size?: number
}

/** 子智能体引用（AGUI 事件 subAgent 字段，后端 crab-chatagent handler/SubAgentRef） */
export interface SubAgentRef {
  subAgentId: string
  subAgentName: string
  /** 每次子智能体调用生成新 UUID，事件按此聚合 */
  invocationId: string
  /** 父级调用的 invocationId（多级委派场景，主智能体直接委派时为 undefined） */
  parentInvocationId?: string
}

/** 子智能体单次执行卡片（一次 invocation 对应一张卡片，按 思考→执行→执行结果→最终回答 顺序展示） */
export interface SubAgentExecution {
  subAgentId: string
  subAgentName: string
  invocationId: string
  parentInvocationId?: string
  /** 任务输入（RUN_STARTED.input.question） */
  question: string
  /** 思考过程（REASONING_* 聚合） */
  reasoning: string
  /** 思考流式输出中（REASONING_END 后清除） */
  reasoningStreaming?: boolean
  /** 工具执行（TOOL_CALL_* 聚合，每个工具含参数与执行结果） */
  toolCalls: ToolCallInfo[]
  /** 最终回答（TEXT_MESSAGE_* 聚合） */
  content: string
  /** 最终回答流式输出中（TEXT_MESSAGE_END 后清除） */
  streaming?: boolean
  /** 运行中（RUN_STARTED ~ RUN_FINISHED） */
  running?: boolean
  /** 挂起等待中（CUSTOM RUN_SUSPENDED，如子智能体内部 askUser 提问；恢复事件到来时清除） */
  suspended?: boolean
  /** 执行错误（RUN_ERROR） */
  error?: string
  /** 下级子智能体卡片（多级委派，按 parentInvocationId 挂载） */
  children: SubAgentExecution[]
  ts: number
}

export interface ChatMessage {
  id: string
  role: "user" | "agent"
  content: string
  /** 该用户消息所属运行的 conversationId（后端每次运行随机生成），用于"删除该条及之后所有对话"定位 */
  conversationId?: string
  /** 用户消息附带的文件/图片 */
  attachments?: ChatAttachment[]
  /** 用户消息随发评论（对历史消息选中文字的批注，content 发送时拼接自包含块） */
  annotations?: ChatAnnotation[]
  /** 运行中的追加消息尚未被 ReAct 循环消费时显示排队状态 */
  queued?: boolean
  command?: ChatCommand
  result?: ChatResult
  /** AGUI TOOL_CALL_* 事件聚合的工具调用列表 */
  toolCalls?: ToolCallInfo[]
  /** 命令待处理中（等待确认或执行中） */
  pending?: boolean
  /** 用户已确认，命令执行中 */
  confirmed?: boolean
  /** 文本流式输出中（TEXT_MESSAGE_END 后清除） */
  streaming?: boolean
  /** AGUI REASONING_* 事件聚合的思考内容（Thinking 阶段） */
  reasoning?: string
  /** 思考流式输出中（REASONING_END 后清除） */
  reasoningStreaming?: boolean
  /** 思考开始时间（REASONING_START 事件时间戳，ms）：过程项按时间排序用；msg.ts 不含此信息 */
  reasoningStartedAt?: number
  /** 正文开始时间（TEXT_MESSAGE_START 事件时间戳，ms）：msg.ts 在 END 时被刷新为完成时间，过程项排序需用开始时间 */
  contentStartedAt?: number
  /** 消息级命令卡创建时间（ops_db_command_pending 等），过程项按时间排序用 */
  commandStartedAt?: number
  /** 子智能体执行卡片（AGUI 事件 subAgent 字段路由聚合，替代常规气泡渲染） */
  subAgent?: SubAgentExecution
  ts: number
}

/** 最近一次模型调用的 token 消耗（AGUI REASONING_END / MODEL_RUN_FINISHED 事件携带） */
export interface TokenUsage {
  /** 输入 token 数（即当前上下文大小） */
  inputToken: number
  outputToken?: number
  /** 命中缓存的输入 token 数 */
  cachedInputToken?: number
  /** 实际响应模型编码（响应 chunk 上报，自动选型时为网关路由结果），用于解析上下文窗口计算占比 */
  model?: string
  /** 输出速度（token/秒）= outputToken / 模型运行耗时（MODEL_RUN_STARTED -> 结束事件） */
  outputSpeed?: number
  /** 本次模型运行耗时（毫秒） */
  durationMs?: number
  ts: number
}

/** 本会话累计 token 消耗（按完整模型调用累加；缓存命中率按累积口径计算） */
export interface TokenTotals {
  /** 累计输入 token 数（各次模型调用的当前上下文大小之和） */
  inputToken: number
  /** 累计命中缓存的输入 token 数；模型从未上报缓存字段时为空 */
  cachedInputToken?: number
}

// 会话
export interface ChatSession {
  id: string
  title: string
  serverIds: string[]
  /** 绑定的目标数据源 id 列表 */
  datasourceIds: string[]
  /** 任务类型（quest_info.quest_type，如「告警分析处理」；普通会话为空） */
  questType?: string
  /** 已归档（列表默认隐藏，双击归档/恢复） */
  archived?: boolean
  messages: ChatMessage[]
  updatedAt: number
  /** AI 正在回复中（RUN_STARTED -> RUN_FINISHED 全周期） */
  isResponding?: boolean
  /** 等待用户回答 askUser 提问（CUSTOM RUN_SUSPENDED -> ASK_USER_ANSWERED） */
  waitingAskUser?: boolean
  /** 最近一次模型调用的 token 消耗 */
  tokenUsage?: TokenUsage
  /** 本会话累计 token 消耗（跨多轮模型调用累加；缓存命中率按累积口径计算） */
  tokenTotals?: TokenTotals
  /** 当前模型运行开始时间（MODEL_RUN_STARTED 事件时间戳，毫秒；运行结束清除），用于计算输出速度 */
  modelRunStartedAt?: number
}

// 审计目标类型（server 服务器 / database 数据库 / local 本地）
export type AuditTargetType = "server" | "database" | "local"

// 审计记录
export interface AuditLog {
  id: string
  ts: number
  server: string
  command: string
  explanation: string // 命令解释（low 档模型生成）
  risk: RiskLevel
  status: ExecStatus
  /** 执行方式：auto 自动执行 / confirm 用户确认执行 / cancel 用户取消执行 */
  execStrategy: ExecStrategy
  duration: number
  exitCode?: number
  /** 执行输出；failed 时为错误内容，cancelled 时为取消原因 */
  output?: string
  /** 目标类型（仅 mock 数据用于类型筛选；真实数据由后端 targetType 过滤） */
  targetType?: AuditTargetType
}

// 告警排查状态（ops_alert.analyze_status）
export type AlertAnalyzeStatus = 'pending' | 'analyzing' | 'done' | 'failed' | 'skipped'

// 告警
export interface Alert {
  id: string
  ts: number
  level: "critical" | "warning" | "info"
  server: string
  message: string
  /** pending / analyzing / done / failed / skipped */
  analyzeStatus?: AlertAnalyzeStatus
  /** 智能体排查结论（阶段 5 联动排查回写） */
  analysis?: string
  /** 0 未恢复 / 1 已恢复 */
  resolved?: number
}

// 监控序列点
export interface MetricPoint {
  t: string
  cpu: number
  memory: number
  disk: number
  /** 网络入速率 KB/s */
  netIn: number
  /** 网络出速率 KB/s */
  netOut: number
  /** 磁盘读速率 KB/s */
  diskRead: number
  /** 磁盘写速率 KB/s */
  diskWrite: number
}

// 快捷指令模板
export interface QuickTemplate {
  id: string
  label: string
  prompt: string
  risk: RiskLevel
}

// 定时任务（巡检）
export interface ScheduleTask {
  id: string
  name: string
  description: string
  cronExpression: string
  taskContent: string
  /** 巡检目标类型：server=服务器 / database=数据库 */
  targetType: 'server' | 'database'
  /** 巡检目标ID列表（空数组=该类型全部目标） */
  targetIds: string[]
  /** 任务类型：dialog=对话任务（到点即触发）/ script=脚本任务（先执行脚本，输出命中匹配值才触发） */
  taskType: 'dialog' | 'script'
  /** 脚本内容（仅脚本任务；触发前在本机执行） */
  scriptContent: string
  /** 脚本输出匹配值（仅脚本任务；执行结果包含该字符串才触发） */
  matchValue: string
  lastRunAt?: number
  createdAt: number
}

// 系统内置任务周期配置（对应 system_config 中的 ops* 键）
export interface BuiltinScheduleConfig {
  /** 指标采样间隔（秒），opsCollectIntervalSec */
  collectSec: number
  /** 小时级聚合间隔（秒），opsAggregateHourlyIntervalSec */
  aggregateHourlySec: number
  /** 日级聚合间隔（秒），opsAggregateDailyIntervalSec */
  aggregateDailySec: number
  /** 智能预测间隔（秒），opsPredictionIntervalSec */
  predictionSec: number
  /** 日报生成时刻 HH:MM，opsReportDailyTime */
  reportDailyTime: string
  /** 周报生成时刻 HH:MM（周一），opsReportWeeklyTime */
  reportWeeklyTime: string
  /** 月报生成时刻 HH:MM（每月 1 日），opsReportMonthlyTime */
  reportMonthlyTime: string
  /** 告警分析防抖窗口（分钟），opsAnalyzeDebounceMin */
  analyzeDebounceMin: number
  /** 告警分析并发上限，opsAnalyzeConcurrency */
  analyzeConcurrency: number
  /** 待排查告警轮询间隔（秒），opsAnalyzePollIntervalSec */
  analyzePollSec: number
  /** 告警触发时是否启动智能体分析，opsAlertSmartAnalysis（默认关闭） */
  smartAnalysis: boolean
  /** 告警自动处理开关，opsAlertAutoHandle（false 时关闭自动修复） */
  alertAutoHandle: boolean
  /** 远程脚本执行确认等级（remoteRunCommand，toolPermissions 中 per-tool confirmLevel，未配置回退 opsScriptConfirmLevel） */
  scriptConfirmLevelExec: string
  /** 远程脚本执行权限（ask=每次询问按等级门槛 / run=直接执行自动） */
  scriptConfirmPermissionExec: string
  /** 本地脚本执行确认等级（localRunCommand，toolPermissions 中 per-tool confirmLevel，未配置回退 opsScriptConfirmLevel） */
  scriptConfirmLevelLocal: string
  /** 本地脚本执行权限（ask=每次询问按等级门槛 / run=直接执行自动） */
  scriptConfirmPermissionLocal: string
  /** CPU 告警阈值（%），opsAlertCpuThreshold */
  alertCpuThreshold: number
  /** 内存告警阈值（%），opsAlertMemoryThreshold */
  alertMemoryThreshold: number
  /** 磁盘告警阈值（%），opsAlertDiskThreshold */
  alertDiskThreshold: number
  /** 速率突增涨幅阈值（%），opsAlertSpikePercent */
  alertSpikePercent: number
  /** 主机失联判定连续失败次数，opsAlertOfflineFailCount */
  alertOfflineFailCount: number
  /** 数据源指标采集间隔（秒），opsDbCollectIntervalSec */
  dbCollectSec: number
  /** 数据源指标小时级聚合间隔（秒），opsDbAggregateHourlyIntervalSec */
  dbAggregateHourlySec: number
  /** 数据源指标日级聚合间隔（秒），opsDbAggregateDailyIntervalSec */
  dbAggregateDailySec: number
  /** 数据库安全巡检间隔（秒），opsDbScanIntervalSec */
  dbScanSec: number
}

// 备份变更类型
export type BackupChangeType = "added" | "modified" | "deleted"

// 知识图谱节点类型（对应后端 kg_entities.type 自由字符串的实际取值）
export type KGNodeType =
    | 'LongTermMemory' // 长期记忆（根）
    | 'DialogueRecord' // 对话记录
    | 'UserProfile' // 用户画像
    | 'FactMemory' // 事实记忆
    | 'ExperienceMemory' // 经验库
    | 'DialogueWorkspace' // 对话工作空间
    | 'DialogueYear' // 对话年份
    | 'DialogueMonth' // 对话月份
    | 'DialogueDay' // 对话日期
    | 'DialogueSummary' // 对话摘要
    | 'Person' // 人物
    | 'Project' // 项目
    | 'Concept' // 概念
    | 'Rule' // 规则
    | 'Action' // 行为/动作

// 知识图谱边类型（后端 kg_relations 无 type 枚举，仅 relation_label；前端统一占位 relates，展示用 label）
export type KGEdgeType = 'relates'

// 知识图谱节点（type 为字符串以兼容后端自由类型；properties 由 attributes 派生）
export interface KGNode {
    id: string
    label: string
    type: string
    description: string
    /** 关联属性，详情面板以键值对展示（由后端 attributes JSON 派生） */
    properties?: { key: string; value: string }[]
    /** 后端原始 attributes（JSON 对象），可选展示 */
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

// 知识图谱边
export interface KGEdge {
    id?: string
    source: string
    target: string
    type: KGEdgeType
    label?: string
}

// 知识图谱
export interface KnowledgeGraph {
    nodes: KGNode[]
    edges: KGEdge[]
}

// 远程文件备份条目
export interface BackupEntry {
  id: string // fileUuid
  serverId: string
  server: string
  filePath: string
  changeType: BackupChangeType
  modifyCount: number
  sizeKb: number
  lastBackupTime: number
  content?: string // 备份内容预览
}
