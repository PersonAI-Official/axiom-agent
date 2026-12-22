import { ref, computed, watch, type Ref } from 'vue'
import { ElLoading, ElMessage } from 'element-plus'
import apiList from '@/api/apiList'
import type { LocalModelTier, LocalProviderFormItem, LocalProviderVo } from '@/api/moudels/config'
import { normalizeLevel, type UsageLevel } from '../stores/config'
import { parseShortcutConfig, setShortcutBindings, type ShortcutMap } from '../stores/keyboardShortcuts'
import { headerAllowlistBlockingError, normalizeHeaderAllowlist } from './headerAllowlist'

/** 允许告警分析处理 LLM 自动修复的场景说明默认值（与后端 DEFAULT_AUTO_FIX_SCOPE / init.sql 种子保持一致） */
export const DEFAULT_OPS_ALERT_AUTO_FIX_SCOPE = `以下是可以自动修复的场景：
磁盘空间不足：自动清理过期日志、临时文件、回收站或缓存目录，必要时对增长过快的日志执行 logrotate 强制轮转或压缩归档。
文件句柄/inode耗尽：自动清理无用句柄，重启或隔离句柄泄漏的进程，释放文件描述符与 inode 资源。
CPU/内存资源耗尽：自动杀掉消耗 CPU/内存最高的进程，重启“僵尸”进程，或对异常占用资源的进程进行隔离与限制；杀进程前可先尝试回收页缓存、整理 swap 等温和手段。
服务/进程未响应：自动重启因OOM（内存溢出）或被系统终止的关键服务进程；若服务因近期配置变更导致启动失败，自动回滚到上一个可用配置后重启。
节点故障：配合容器编排平台，自动将故障节点上的业务实例迁移至健康节点。
异常流量/攻击：自动触发防火墙策略，封锁恶意IP，或对异常来源执行限流。
系统时间漂移：自动重启校时服务（chronyd/ntpd）并强制同步系统时间。
DNS解析故障：自动刷新 DNS 缓存，必要时切换备用 DNS 服务器。
端口/连接耗尽（如TIME_WAIT堆积）：自动调整内核连接复用参数，或重启泄漏连接的应用进程。
证书即将过期：自动执行证书续期并重载依赖该证书的服务。
修复完成后需重新检查相关指标确认告警已恢复，未恢复时停止重复修复并给出人工处理建议。
其他情况的问题或故障，只需要分析原因即可。`

/** 允许数据库告警分析处理 LLM 自动修复的场景说明默认值（与后端 DEFAULT_DB_AUTO_FIX_SCOPE / lib.rs 种子保持一致） */
export const DEFAULT_OPS_DB_AUTO_FIX_SCOPE = `以下是可以自动修复的场景：
连接数耗尽：自动终止（killSession）空闲或长时间无活动的会话，释放连接资源。
慢查询/长查询堆积：自动终止执行时间过长的查询会话，恢复实例响应能力。
长事务/死锁：自动终止阻塞其他会话的长事务或死锁会话。
Redis 缓存异常：自动清理过期 key 或执行低危清理命令。
其他情况的问题或故障，只需要分析原因即可。`

/** 危险扫描病毒指纹名单默认值（与后端 ops_scan_rules.rs 的 DEFAULT_VIRUS_* 常量保持一致；
 * 旧库无配置键时由该默认值兜底，用户清空保存后同样回退默认） */
export const DEFAULT_OPS_VIRUS_PROC_FP =
    'masscan|pnscan|zmap|zgrab|hydra|medusa|ncrack|kthreaddi|sysupdate|sysguard|gates\\.lod|moni\\.lod'
export const DEFAULT_OPS_VIRUS_LKM_FP = 'diamorphine|suterusu|reptile|adore|knark|enyelkm|mod_rootme'
export const DEFAULT_OPS_VIRUS_FILE_PATTERN =
    'kinsing|kdevtmpfsi|xmrig|minerd|watchbog|kthreaddi|sysguard|gates\\.lod|moni\\.lod|masscan'

/** 嵌入模型来源取值（对应 system_config.embeddingVendor）：远程网关（默认）/ 自定义直连 */
export const EMBEDDING_VENDOR_REMOTE = 'server_remote'
export const EMBEDDING_VENDOR_CUSTOM = 'openai'

// ─── 本地模型供应商（历史 localModelHighList 自动折算） ───

/** 档位归一化：兼容中文/大写/medium 写法，非法值回退高档 */
export const normalizeLocalTier = (raw: unknown): LocalModelTier => {
    const v = String(raw ?? '').trim().toLowerCase()
    if (['low', 'l', '低', '低档'].includes(v)) return 'low'
    if (['middle', 'medium', 'mid', 'm', '中', '中档'].includes(v)) return 'middle'
    return 'high'
}

/** 生成供应商稳定标识（编辑/删除与密钥沿用匹配） */
export const newProviderId = () => `provider-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`

/** 由接入地址推导供应商显示名（与后端 derive_provider_name 口径一致） */
export const deriveProviderName = (url: string) => {
    const lower = (url || '').trim().toLowerCase()
    const keywords: Array<[string, string]> = [
        ['deepseek', 'DeepSeek'],
        ['dashscope', '通义千问'],
        ['aliyuncs', '通义千问'],
        ['bigmodel', '智谱GLM'],
        ['moonshot', 'Kimi'],
        ['minimax', 'MiniMax'],
        ['volces', '火山'],
        ['volcengine', '火山'],
        ['openrouter', 'OpenRouter'],
        ['openai', 'OpenAI'],
        ['baidubce', '百度千帆'],
        ['qianfan', '百度千帆'],
    ]
    const hit = keywords.find(([kw]) => lower.includes(kw))
    if (hit) return hit[1]
    const authority = lower.includes('://') ? lower.split('://')[1] : lower
    const hostWithPort = authority.split(/[/?]/)[0] || ''
    const host = hostWithPort.startsWith('[')
        ? hostWithPort.split(']')[0].slice(1)
        : hostWithPort.split(':')[0]
    if (!host) return '自定义供应商'
    const octets = host.split('.').map((s) => Number(s))
    const isPrivateIp = octets.length === 4
        && octets.every((n) => Number.isInteger(n) && n >= 0 && n <= 255)
        && (octets[0] === 127
            || octets[0] === 10
            || octets[0] === 0
            || (octets[0] === 192 && octets[1] === 168)
            || (octets[0] === 172 && octets[1] >= 16 && octets[1] <= 31))
    if (host === 'localhost' || host.endsWith('.local') || host === '0.0.0.0' || isPrivateIp) return '本地部署'
    return host
}

/**
 * 解析供应商列表配置（新键 localModelProviders）。
 * 密钥读取时置空并只保留 apiKeySet 标记（后端下发掩码），保存时留空即沿用旧密钥。
 */
const parseLocalProviders = (raw: string): LocalProviderFormItem[] => {
    try {
        const list = JSON.parse(raw || '[]')
        if (!Array.isArray(list)) return []
        return list
            .filter((p: any) => p && (p.url || p.name))
            .map((p: any) => ({
                id: String(p.id || newProviderId()),
                builtinId: String(p.builtinId || ''),
                name: String(p.name || ''),
                url: String(p.url || ''),
                apiKey: '',
                apiKeySet: Boolean(p.apiKeySet) || Boolean(p.apiKey),
                envKey: String(p.envKey || ''),
                protocol: 'openai' as const,
                models: Array.isArray(p.models)
                    ? p.models
                        .filter((m: any) => m && (m.code || m.name))
                        .map((m: any) => ({
                            code: String(m.code || m.name || ''),
                            name: String(m.name || ''),
                            tier: normalizeLocalTier(m.tier),
                            multimodal: m.multimodal === undefined ? true : Boolean(m.multimodal),
                            contextLength: Number(m.contextLength) || 0,
                        }))
                    : [],
            }))
    } catch {
        return []
    }
}

/**
 * 历史数据折算：旧 localModelHighList / 旧单键 → 供应商列表。
 * 同一接入地址合并为一个供应商，历史模型按高档（high）处理，密钥保留「已配置」标记。
 */
const legacyProvidersFromConfig = (configMap: Record<string, string>): LocalProviderFormItem[] => {
    const legacyLocalUrl = configMap['localModelUrl'] || ''
    const legacyLocalKeyConfigured = configMap['localModelApiKey'] === '******'
    const legacyLocalKey = legacyLocalKeyConfigured ? '' : (configMap['localModelApiKey'] || '')
    const legacyHighName = configMap['localModelHighName'] || ''
    const legacyHighUrl = configMap['localModelHighUrl'] || legacyLocalUrl
    const legacyHighKeyConfigured = configMap['localModelHighApiKey'] === '******' || legacyLocalKeyConfigured
    const legacyHighKey = legacyHighKeyConfigured ? '' : (configMap['localModelHighApiKey'] || legacyLocalKey)
    const legacyMultimodal = configMap['localModelHighMultimodal']
        ? configMap['localModelHighMultimodal'] === 'true'
        : true
    const legacyContextLength = Number(configMap['localModelHighContextLength']) || 0

    type LegacyItem = { name: string, url: string, apiKey: string, apiKeySet: boolean, multimodal: boolean, contextLength: number }
    let items: LegacyItem[] = []
    try {
        const rawList = JSON.parse(configMap['localModelHighList'] || '[]')
        if (Array.isArray(rawList)) {
            items = rawList
                .filter((it: any) => it && (it.name || it.url))
                .map((it: any) => ({
                    name: String(it.name || ''),
                    url: String(it.url || ''),
                    apiKey: '',
                    apiKeySet: Boolean(it.apiKeySet),
                    multimodal: it.multimodal === undefined ? true : Boolean(it.multimodal),
                    contextLength: Number(it.contextLength) || 0,
                }))
        }
    } catch {
        items = []
    }
    if (items.length === 0 && legacyHighName) {
        items = [{
            name: legacyHighName,
            url: legacyHighUrl,
            apiKey: legacyHighKey,
            apiKeySet: legacyHighKeyConfigured,
            multimodal: legacyMultimodal,
            contextLength: legacyContextLength,
        }]
    }

    const providers: LocalProviderFormItem[] = []
    for (const item of items) {
        const url = item.url.trim()
        if (!url || !item.name.trim()) continue
        let provider = providers.find((p) => p.url.trim().toLowerCase() === url.toLowerCase())
        if (!provider) {
            provider = {
                id: newProviderId(),
                builtinId: '',
                name: deriveProviderName(url),
                url,
                apiKey: '',
                apiKeySet: false,
                envKey: '',
                protocol: 'openai',
                models: [],
            }
            providers.push(provider)
        }
        if (item.apiKeySet) provider.apiKeySet = true
        provider.models.push({
            code: item.name.trim(),
            name: item.name.trim(),
            tier: 'high',
            multimodal: item.multimodal,
            contextLength: item.contextLength,
        })
    }
    return providers
}

export type SettingsForm = {
    modelVendor: string
    modelUrl: string
    modelName: string
    apiKey: string
    modelMultimodal: boolean
    useRemoteModel: boolean
    /** 本地模型供应商（每个供应商维护高/中/低档模型目录） */
    localModelProviders: LocalProviderFormItem[]
    /** 嵌入模型来源：server_remote=远程网关（默认，服务端托管模型与密钥）/ openai=自定义直连 */
    embeddingVendor: string
    /** 嵌入模型编码：远程为下拉所选模型编码，自定义为服务端要求的模型名 */
    embeddingModelCode: string
    /** 自定义嵌入模型的服务地址（OpenAI 兼容 base 或完整 /embeddings 地址） */
    embeddingModelUrl: string
    /** 自定义嵌入模型的 API Key（读取时已掩码） */
    embeddingApiKey: string
    /** 嵌入 API Key 此前已配置：留空保存表示沿用旧密钥 */
    embeddingApiKeySet: boolean
    systemId: string
    baseUrl: string
    reactMaxIterations: number
    loopRepeatWarnAfter: number
    loopRepeatStopAfter: number
    loopRepeatIntervalMs: number
    loopFailureWarnAfter: number
    loopFailureStopAfter: number
    loopIgnoreTools: string
    loopRestartTools: string
    sessionMinOriWindowSize: number
    sessionShortSize: number
    serverUrl: string
    workspacePath: string
    opsInspectionTimeoutMin: number
    opsAlertCpuThreshold: number
    opsAlertMemoryThreshold: number
    opsAlertDiskThreshold: number
    opsAlertConnThreshold: number
    opsAlertThreadThreshold: number
    opsAlertBandwidthThreshold: number
    opsAlertSpikePercent: number
    opsAlertNetSpikeFloorKbps: number
    opsAlertDiskSpikeFloorKbps: number
    opsAlertOfflineFailCount: number
    opsAlertAutoHandle: boolean
    opsAlertAutoFixScope: string
    opsAlertFixRejectLevel: string
    opsAlertAnalyzeRejectLevel: string
    opsDbAutoHandle: boolean
    opsDbAutoFixScope: string
    opsDbFixRejectLevel: string
    opsDbAnalyzeRejectLevel: string
    opsDbReadOnlyEnabled: boolean
    opsCollectIntervalSec: number
    opsUrlProbeEnabled: boolean
    opsUrlProbeTimeoutSec: number
    opsMetricRetentionHours: number
    opsPredictionRetentionDays: number
    opsAnalyzeDebounceMin: number
    opsAnalyzeConcurrency: number
    opsVirusProcFp: string
    opsVirusLkmFp: string
    opsVirusFilePattern: string
    /** 看板 HTTP 请求头白名单（每行一个头名，大小写不敏感）：在内置放行的三头之外**追加**放行；空 = 只有内置三头 */
    widgetHttpHeaderAllowlist: string
    notifyDisplayEnabled: boolean
    usageLevel: UsageLevel
    keyboardShortcuts: ShortcutMap
    soulContent: string
}

export interface UseSettingsFormOptions {
    modelValue: Ref<boolean>
    onClose: () => void
    onSaved: () => void
}

export const useSettingsForm = (options: UseSettingsFormOptions) => {
    const { modelValue, onClose, onSaved } = options
    const $api = apiList as any

    const settingsForm = ref<SettingsForm>({
        modelVendor: 'server_remote',
        modelUrl: '',
        modelName: '',
        apiKey: '',
        modelMultimodal: false,
        useRemoteModel: true,
        localModelProviders: [],
        embeddingVendor: EMBEDDING_VENDOR_REMOTE,
        embeddingModelCode: '',
        embeddingModelUrl: '',
        embeddingApiKey: '',
        embeddingApiKeySet: false,
        systemId: '',
        baseUrl: '',
        reactMaxIterations: 100,
        loopRepeatWarnAfter: 3,
        loopRepeatStopAfter: 5,
        loopRepeatIntervalMs: 5000,
        loopFailureWarnAfter: 3,
        loopFailureStopAfter: 5,
        loopIgnoreTools: 'addTodoItem,updateTodoItem,completeTodoItem',
        loopRestartTools: 'localWaitCommand,remoteGetExecOutput,askUser',
        sessionMinOriWindowSize: 3,
        sessionShortSize: 12,
        serverUrl: '',
        workspacePath: '',
        opsInspectionTimeoutMin: 30,
        opsAlertCpuThreshold: 90,
        opsAlertMemoryThreshold: 85,
        opsAlertDiskThreshold: 85,
        opsAlertConnThreshold: 85,
        opsAlertThreadThreshold: 85,
        opsAlertBandwidthThreshold: 85,
        opsAlertSpikePercent: 300,
        opsAlertNetSpikeFloorKbps: 1024,
        opsAlertDiskSpikeFloorKbps: 5120,
        opsAlertOfflineFailCount: 3,
        opsAlertAutoHandle: true,
        opsAlertAutoFixScope: DEFAULT_OPS_ALERT_AUTO_FIX_SCOPE,
        opsAlertFixRejectLevel: 'high',
        opsAlertAnalyzeRejectLevel: 'medium',
        opsDbAutoHandle: false,
        opsDbAutoFixScope: DEFAULT_OPS_DB_AUTO_FIX_SCOPE,
        opsDbFixRejectLevel: 'high',
        opsDbAnalyzeRejectLevel: 'medium',
        opsDbReadOnlyEnabled: true,
        opsCollectIntervalSec: 60,
        opsUrlProbeEnabled: true,
        opsUrlProbeTimeoutSec: 5,
        opsMetricRetentionHours: 24,
        opsPredictionRetentionDays: 90,
        opsAnalyzeDebounceMin: 120,
        opsAnalyzeConcurrency: 2,
        opsVirusProcFp: DEFAULT_OPS_VIRUS_PROC_FP,
        opsVirusLkmFp: DEFAULT_OPS_VIRUS_LKM_FP,
        opsVirusFilePattern: DEFAULT_OPS_VIRUS_FILE_PATTERN,
        // 空 = 只有内置三头 authorization/content-type/accept（追加放行，不是「全部拒绝」也不是「取代内置头」）
        widgetHttpHeaderAllowlist: '',
        notifyDisplayEnabled: true,
        usageLevel: 'basic',
        keyboardShortcuts: parseShortcutConfig(),
        soulContent: '',
    })

    const applySettingsFormPatch = (patch: Partial<SettingsForm>) => {
        Object.assign(settingsForm.value, patch)
    }

    const activeTab = ref('system')
    const saving = ref(false)

    const hasSettingsFooter = computed(() => ['system', 'ops', 'soul', 'model', 'shortcuts'].includes(activeTab.value))

    const cleanUrl = (url: string) => {
        if (!url) return ''
        return url.replace(/\/chat\/completions\/?$/, '').replace(/\/embeddings\/?$/, '').replace(/\/$/, '')
    }

    const fetchConfig = async () => {
        const res = await $api.config.getConfigList()
        if (res && Array.isArray(res)) {
            const configMap: Record<string, string> = {}
            res.forEach((item: any) => {
                configMap[item.configKey] = item.configValue
            })
            const readNumberOr = (key: string, fallback: number) => {
                const raw = configMap[key]
                if (raw === undefined || raw === null || raw === '') return fallback
                const parsed = Number(raw)
                return Number.isFinite(parsed) ? parsed : fallback
            }
            const readTextOr = (key: string, fallback: string) => configMap[key] !== undefined ? configMap[key] : fallback
            // 供应商配置优先；新键不存在（或为空串）时把历史本地高档模型列表折算为供应商，
            // 保证老用户升级后模型不丢失（档位记为 high）。
            const hasProvidersKey = Object.prototype.hasOwnProperty.call(configMap, 'localModelProviders')
            const localModelProviders = hasProvidersKey
                ? parseLocalProviders(configMap['localModelProviders'] || '[]')
                : legacyProvidersFromConfig(configMap)
            settingsForm.value = {
                modelVendor: configMap['modelVendor'] || 'server_remote',
                modelUrl: cleanUrl(configMap['modelUrl'] || ''),
                modelName: configMap['modelName'] || '',
                apiKey: configMap['apiKey'] === '******' ? '' : (configMap['apiKey'] || ''),
                modelMultimodal: configMap['modelMultimodal'] === 'true',
                useRemoteModel: configMap['useRemoteModel']
                    ? configMap['useRemoteModel'] === 'true'
                    : (configMap['modelVendor'] || 'server_remote') === 'server_remote',
                localModelProviders,
                // 嵌入模型：来源缺省按远程网关；旧库 embeddingModelCode 可能是占位值 default，
                // 由模型配置页在加载远程模型列表后纠正为真实编码
                embeddingVendor: configMap['embeddingVendor'] === EMBEDDING_VENDOR_CUSTOM
                    ? EMBEDDING_VENDOR_CUSTOM
                    : EMBEDDING_VENDOR_REMOTE,
                embeddingModelCode: configMap['embeddingModelCode'] || '',
                embeddingModelUrl: cleanUrl(configMap['embeddingModelUrl'] || ''),
                embeddingApiKey: configMap['embeddingApiKey'] === '******' ? '' : (configMap['embeddingApiKey'] || ''),
                embeddingApiKeySet: configMap['embeddingApiKey'] === '******',
                systemId: configMap['systemId'] || '',
                baseUrl: configMap['baseUrl'] || '',
                reactMaxIterations: Number(configMap['reactMaxIterations']) || 100,
                loopRepeatWarnAfter: readNumberOr('loopRepeatWarnAfter', 3),
                loopRepeatStopAfter: readNumberOr('loopRepeatStopAfter', 5),
                loopRepeatIntervalMs: readNumberOr('loopRepeatIntervalMs', 5000),
                loopFailureWarnAfter: readNumberOr('loopFailureWarnAfter', 3),
                loopFailureStopAfter: readNumberOr('loopFailureStopAfter', 5),
                loopIgnoreTools: readTextOr('loopIgnoreTools', 'addTodoItem,updateTodoItem,completeTodoItem'),
                loopRestartTools: readTextOr('loopRestartTools', 'localWaitCommand,remoteGetExecOutput,askUser'),
                sessionMinOriWindowSize: Number(configMap['sessionMinOriWindowSize']) || 3,
                sessionShortSize: Number(configMap['sessionShortSize']) || 12,
                // 后端运行时读取兼容键 serverurl；同时兼容历史错误写入的 serverUrl。
                serverUrl: configMap['serverurl'] || configMap['serverUrl'] || '',
                workspacePath: configMap['workspacePath'] || '',
                opsInspectionTimeoutMin: Number(configMap['opsInspectionTimeoutMin']) || 30,
                opsAlertCpuThreshold: Number(configMap['opsAlertCpuThreshold']) || 90,
                opsAlertMemoryThreshold: Number(configMap['opsAlertMemoryThreshold']) || 85,
                opsAlertDiskThreshold: Number(configMap['opsAlertDiskThreshold']) || 85,
                opsAlertConnThreshold: Number(configMap['opsAlertConnThreshold']) || 85,
                opsAlertThreadThreshold: Number(configMap['opsAlertThreadThreshold']) || 85,
                opsAlertBandwidthThreshold: Number(configMap['opsAlertBandwidthThreshold']) || 85,
                opsAlertSpikePercent: Number(configMap['opsAlertSpikePercent']) || 300,
                opsAlertNetSpikeFloorKbps: Number(configMap['opsAlertNetSpikeFloorKbps']) || 1024,
                opsAlertDiskSpikeFloorKbps: Number(configMap['opsAlertDiskSpikeFloorKbps']) || 5120,
                opsAlertOfflineFailCount: Number(configMap['opsAlertOfflineFailCount']) || 3,
                opsAlertAutoHandle: configMap['opsAlertAutoHandle'] !== 'false',
                opsAlertAutoFixScope: configMap['opsAlertAutoFixScope'] || DEFAULT_OPS_ALERT_AUTO_FIX_SCOPE,
                opsAlertFixRejectLevel: configMap['opsAlertFixRejectLevel'] || 'high',
                opsAlertAnalyzeRejectLevel: configMap['opsAlertAnalyzeRejectLevel'] || 'medium',
                opsDbAutoHandle: configMap['opsDbAutoHandle'] === 'true',
                opsDbAutoFixScope: configMap['opsDbAutoFixScope'] || DEFAULT_OPS_DB_AUTO_FIX_SCOPE,
                opsDbFixRejectLevel: configMap['opsDbFixRejectLevel'] || 'high',
                opsDbAnalyzeRejectLevel: configMap['opsDbAnalyzeRejectLevel'] || 'medium',
                opsDbReadOnlyEnabled: configMap['opsDbReadOnlyEnabled'] !== 'false',
                opsCollectIntervalSec: Number(configMap['opsCollectIntervalSec']) || 60,
                opsUrlProbeEnabled: configMap['opsUrlProbeEnabled'] !== '0' && configMap['opsUrlProbeEnabled'] !== 'false',
                opsUrlProbeTimeoutSec: Number(configMap['opsUrlProbeTimeoutSec']) || 5,
                opsMetricRetentionHours: Number(configMap['opsMetricRetentionHours']) || 24,
                opsPredictionRetentionDays: Number(configMap['opsPredictionRetentionDays']) || 90,
                opsAnalyzeDebounceMin: Number(configMap['opsAnalyzeDebounceMin']) || 120,
                opsAnalyzeConcurrency: Number(configMap['opsAnalyzeConcurrency']) || 2,
                opsVirusProcFp: configMap['opsVirusProcFp'] || DEFAULT_OPS_VIRUS_PROC_FP,
                opsVirusLkmFp: configMap['opsVirusLkmFp'] || DEFAULT_OPS_VIRUS_LKM_FP,
                opsVirusFilePattern: configMap['opsVirusFilePattern'] || DEFAULT_OPS_VIRUS_FILE_PATTERN,
                // 未配置 = 空串（后端仍按内置三头放行），不在前端补默认值以免「看起来已配置」
                widgetHttpHeaderAllowlist: configMap['widgetHttpHeaderAllowlist'] || '',
                // 通知显示：缺省（未配置过）默认显示
                notifyDisplayEnabled: configMap['notifyDisplayEnabled'] !== 'false',
                // 使用等级：缺省回退初级（与后端解析规则一致）
                usageLevel: normalizeLevel(configMap['usageLevel']),
                keyboardShortcuts: parseShortcutConfig(configMap['keyboardShortcuts']),
                soulContent: configMap['soulContent'] || '',
            }
        }
    }

    /** 本地供应商校验：返回首个错误文案，全部合法返回 null（无供应商视为远程模式，不校验） */
    const localProvidersValidationError = (): string | null => {
        const providers = settingsForm.value.localModelProviders || []
        for (let i = 0; i < providers.length; i++) {
            const provider = providers[i]
            const label = provider.name.trim() || `供应商 ${i + 1}`
            if (!provider.url.trim()) return `请填写「${label}」的 API 地址`
            if (!provider.models.length) return `「${label}」至少配置一个模型`
            for (let j = 0; j < provider.models.length; j++) {
                if (!provider.models[j].code.trim()) {
                    return `请填写「${label}」第 ${j + 1} 个模型的模型编码`
                }
            }
        }
        return null
    }

    const saveSettings = async () => {
        if (saving.value) {
            return
        }
        let loading: ReturnType<typeof ElLoading.service> | null = null
        try {
            const currentTab = activeTab.value
            // 看板 HTTP 请求头白名单：非法头名一律阻止保存（不允许静默过滤非法行后提交）
            const headerInvalid = headerAllowlistBlockingError(settingsForm.value.widgetHttpHeaderAllowlist)
            if (headerInvalid) {
                ElMessage.warning(headerInvalid)
                return
            }
            if (currentTab === 'model') {
                // 本地模式自动判定：存在供应商卡片即按本地模式保存（无供应商 = 远程模式）
                if ((settingsForm.value.localModelProviders || []).length > 0) {
                    const invalid = localProvidersValidationError()
                    if (invalid) {
                        ElMessage.warning(invalid)
                        return
                    }
                }
                // 嵌入模型：自定义直连需地址/模型编码/API Key（远程模式由服务端托管，无需填写）
                if (settingsForm.value.embeddingVendor === EMBEDDING_VENDOR_CUSTOM) {
                    if (!settingsForm.value.embeddingModelUrl.trim()) {
                        ElMessage.warning('请填写自定义嵌入模型的服务地址')
                        return
                    }
                    if (!settingsForm.value.embeddingModelCode.trim()) {
                        ElMessage.warning('请填写自定义嵌入模型的模型编码')
                        return
                    }
                    if (!settingsForm.value.embeddingApiKey.trim() && !settingsForm.value.embeddingApiKeySet) {
                        ElMessage.warning('请填写自定义嵌入模型的 API Key')
                        return
                    }
                }
            }
            if (currentTab === 'system') {
                const thresholdPairs = [
                    { warn: settingsForm.value.loopRepeatWarnAfter, stop: settingsForm.value.loopRepeatStopAfter, label: '重复调用' },
                    { warn: settingsForm.value.loopFailureWarnAfter, stop: settingsForm.value.loopFailureStopAfter, label: '连续失败' },
                ]
                for (const { warn, stop, label } of thresholdPairs) {
                    if ((warn !== 0 && (!Number.isInteger(warn) || warn < 2)) || (stop !== 0 && (!Number.isInteger(stop) || stop < 2))) {
                        ElMessage.warning(`${label}提醒/终止次数必须为 0（关闭）或 >= 2 的整数`)
                        return
                    }
                    if (warn > 0 && stop > 0 && warn >= stop) {
                        ElMessage.warning(`${label}提醒次数必须小于终止次数`)
                        return
                    }
                }
                if (!Number.isInteger(settingsForm.value.loopRepeatIntervalMs) || settingsForm.value.loopRepeatIntervalMs < 0) {
                    ElMessage.warning('相同调用间隔阈值必须为不小于 0 的整数（毫秒）')
                    return
                }
                if (!settingsForm.value.sessionMinOriWindowSize || settingsForm.value.sessionMinOriWindowSize < 1) {
                    ElMessage.warning('会话历史窗口原始记录最小值必须大于 0')
                    return
                }
                if (!settingsForm.value.sessionShortSize || settingsForm.value.sessionShortSize < 1) {
                    ElMessage.warning('短期记忆会话个数必须大于 0')
                    return
                }
            }
            if (currentTab === 'ops') {
                if (!settingsForm.value.opsInspectionTimeoutMin || settingsForm.value.opsInspectionTimeoutMin < 1) {
                    ElMessage.warning('巡检任务执行超时时间必须大于 0')
                    return
                }
                const thresholdFields = [
                    { key: 'opsAlertCpuThreshold', label: 'CPU 告警阈值' },
                    { key: 'opsAlertMemoryThreshold', label: '内存告警阈值' },
                    { key: 'opsAlertDiskThreshold', label: '磁盘告警阈值' },
                    { key: 'opsAlertConnThreshold', label: '连接数占比告警阈值' },
                    { key: 'opsAlertThreadThreshold', label: '线程数占比告警阈值' },
                    { key: 'opsAlertBandwidthThreshold', label: '带宽占比告警阈值' },
                ] as const
                for (const { key, label } of thresholdFields) {
                    const value = settingsForm.value[key]
                    if (value === undefined || value === null || Number.isNaN(value) || value < 0 || value > 100) {
                        ElMessage.warning(`${label}必须在 0-100 之间`)
                        return
                    }
                }
                if (!settingsForm.value.opsAlertSpikePercent || settingsForm.value.opsAlertSpikePercent < 10 || settingsForm.value.opsAlertSpikePercent > 10000) {
                    ElMessage.warning('速率突增告警百分比必须在 10-10000 之间')
                    return
                }
                if (settingsForm.value.opsAlertNetSpikeFloorKbps === undefined || settingsForm.value.opsAlertNetSpikeFloorKbps === null || settingsForm.value.opsAlertNetSpikeFloorKbps < 0) {
                    ElMessage.warning('网络速率突增下限不能小于 0')
                    return
                }
                if (settingsForm.value.opsAlertDiskSpikeFloorKbps === undefined || settingsForm.value.opsAlertDiskSpikeFloorKbps === null || settingsForm.value.opsAlertDiskSpikeFloorKbps < 0) {
                    ElMessage.warning('磁盘 IO 速率突增下限不能小于 0')
                    return
                }
                if (!settingsForm.value.opsAlertOfflineFailCount || settingsForm.value.opsAlertOfflineFailCount < 1) {
                    ElMessage.warning('主机失联判定失败次数必须大于 0')
                    return
                }
                if (!settingsForm.value.opsCollectIntervalSec || settingsForm.value.opsCollectIntervalSec < 10 || settingsForm.value.opsCollectIntervalSec > 3600) {
                    ElMessage.warning('运维指标采集间隔必须在 10-3600 秒之间')
                    return
                }
                if (!Number.isInteger(settingsForm.value.opsUrlProbeTimeoutSec) || settingsForm.value.opsUrlProbeTimeoutSec < 1 || settingsForm.value.opsUrlProbeTimeoutSec > 60) {
                    ElMessage.warning('访问探测超时时间必须为 1-60 的整数')
                    return
                }
                if (!settingsForm.value.opsMetricRetentionHours || settingsForm.value.opsMetricRetentionHours < 1) {
                    ElMessage.warning('指标明细保留时长必须大于 0')
                    return
                }
                if (!settingsForm.value.opsPredictionRetentionDays || settingsForm.value.opsPredictionRetentionDays < 1) {
                    ElMessage.warning('预测结果保留天数必须大于 0')
                    return
                }
                if (!settingsForm.value.opsAnalyzeDebounceMin || settingsForm.value.opsAnalyzeDebounceMin < 1) {
                    ElMessage.warning('告警排查防抖窗口必须大于 0')
                    return
                }
                if (!settingsForm.value.opsAnalyzeConcurrency || settingsForm.value.opsAnalyzeConcurrency < 1) {
                    ElMessage.warning('告警排查并发上限必须大于 0')
                    return
                }
            }

            saving.value = true
            loading = ElLoading.service({
                lock: true,
                text: '正在保存配置并等待客户端初始化...',
                background: 'rgba(244, 246, 249, 0.78)'
            })

            if (currentTab === 'model') {
                // 存在供应商即本地模式（纯本地或混合）；无供应商 = 远程模式
                const providers = settingsForm.value.localModelProviders || []
                if (providers.length > 0) {
                    // 本地模型模式：供应商 + 高/中/低档模型目录；密钥留空且此前已配置 → 后端沿用旧密钥
                    const list: LocalProviderVo[] = providers.map(provider => ({
                        id: provider.id,
                        builtinId: provider.builtinId,
                        name: provider.name.trim(),
                        url: provider.url.trim(),
                        apiKey: provider.apiKeySet && !provider.apiKey.trim() ? '' : provider.apiKey.trim(),
                        apiKeyConfigured: provider.apiKeySet && !provider.apiKey.trim(),
                        envKey: provider.envKey,
                        protocol: provider.protocol || 'openai',
                        models: provider.models.map(model => ({
                            code: model.code.trim(),
                            name: model.name.trim(),
                            tier: model.tier,
                            multimodal: model.multimodal,
                            contextLength: Number(model.contextLength) || 0,
                        })),
                    }))
                    await $api.config.updateModelConfig({
                        useRemoteModel: false,
                        localModelProviders: list,
                    })
                } else {
                    // 远程模式：模型由服务端提供，仅记录使用方式与远程服务标识
                    await $api.config.updateModelConfig({
                        useRemoteModel: true,
                        modelVendor: 'server_remote',
                    })
                }
                // 嵌入模型：远程（默认，服务端托管）/ 自定义（OpenAI 兼容直连）。
                // apiKey 留空且此前已配置 → 不提交该字段，后端保留旧密钥；
                // 远程模式不写地址与密钥，也不清空模型编码（远程列表为空时保留库中原值，
                // 由服务端在启用模型间路由），避免覆盖用户曾填写的自定义配置。
                await $api.config.updateEmbeddingConfig({
                    vendor: settingsForm.value.embeddingVendor === EMBEDDING_VENDOR_CUSTOM
                        ? EMBEDDING_VENDOR_CUSTOM
                        : EMBEDDING_VENDOR_REMOTE,
                    modelCode: settingsForm.value.embeddingModelCode.trim() || undefined,
                    customUrl: settingsForm.value.embeddingVendor === EMBEDDING_VENDOR_CUSTOM
                        ? settingsForm.value.embeddingModelUrl.trim()
                        : undefined,
                    apiKey: settingsForm.value.embeddingApiKey.trim() || undefined,
                })
            }

            if (currentTab === 'system') {
                await $api.config.updateSystemConfig({
                    baseUrl: settingsForm.value.baseUrl,
                    reactMaxIterations: settingsForm.value.reactMaxIterations,
                    loopRepeatWarnAfter: settingsForm.value.loopRepeatWarnAfter,
                    loopRepeatStopAfter: settingsForm.value.loopRepeatStopAfter,
                    loopRepeatIntervalMs: settingsForm.value.loopRepeatIntervalMs,
                    loopFailureWarnAfter: settingsForm.value.loopFailureWarnAfter,
                    loopFailureStopAfter: settingsForm.value.loopFailureStopAfter,
                    loopIgnoreTools: settingsForm.value.loopIgnoreTools,
                    loopRestartTools: settingsForm.value.loopRestartTools,
                    sessionMinOriWindowSize: settingsForm.value.sessionMinOriWindowSize,
                    sessionShortSize: settingsForm.value.sessionShortSize,
                    serverUrl: settingsForm.value.serverUrl,
                    workspacePath: settingsForm.value.workspacePath,
                    notifyDisplayEnabled: settingsForm.value.notifyDisplayEnabled,
                })
            }
            if (currentTab === 'shortcuts') {
                await $api.config.updateSystemConfig({
                    keyboardShortcuts: JSON.stringify(settingsForm.value.keyboardShortcuts),
                })
                setShortcutBindings(settingsForm.value.keyboardShortcuts)
            }
            if (currentTab === 'ops') {
                await $api.config.updateSystemConfig({
                    opsInspectionTimeoutMin: settingsForm.value.opsInspectionTimeoutMin,
                    opsAlertCpuThreshold: settingsForm.value.opsAlertCpuThreshold,
                    opsAlertMemoryThreshold: settingsForm.value.opsAlertMemoryThreshold,
                    opsAlertDiskThreshold: settingsForm.value.opsAlertDiskThreshold,
                    opsAlertConnThreshold: settingsForm.value.opsAlertConnThreshold,
                    opsAlertThreadThreshold: settingsForm.value.opsAlertThreadThreshold,
                    opsAlertBandwidthThreshold: settingsForm.value.opsAlertBandwidthThreshold,
                    opsAlertSpikePercent: settingsForm.value.opsAlertSpikePercent,
                    opsAlertNetSpikeFloorKbps: settingsForm.value.opsAlertNetSpikeFloorKbps,
                    opsAlertDiskSpikeFloorKbps: settingsForm.value.opsAlertDiskSpikeFloorKbps,
                    opsAlertOfflineFailCount: settingsForm.value.opsAlertOfflineFailCount,
                    opsAlertAutoHandle: settingsForm.value.opsAlertAutoHandle,
                    opsAlertAutoFixScope: settingsForm.value.opsAlertAutoFixScope,
                    opsAlertFixRejectLevel: settingsForm.value.opsAlertFixRejectLevel,
                    opsAlertAnalyzeRejectLevel: settingsForm.value.opsAlertAnalyzeRejectLevel,
                    opsDbAutoHandle: settingsForm.value.opsDbAutoHandle,
                    opsDbAutoFixScope: settingsForm.value.opsDbAutoFixScope,
                    opsDbFixRejectLevel: settingsForm.value.opsDbFixRejectLevel,
                    opsDbAnalyzeRejectLevel: settingsForm.value.opsDbAnalyzeRejectLevel,
                    opsDbReadOnlyEnabled: settingsForm.value.opsDbReadOnlyEnabled,
                    opsCollectIntervalSec: settingsForm.value.opsCollectIntervalSec,
                    opsUrlProbeEnabled: settingsForm.value.opsUrlProbeEnabled,
                    opsUrlProbeTimeoutSec: settingsForm.value.opsUrlProbeTimeoutSec,
                    opsMetricRetentionHours: settingsForm.value.opsMetricRetentionHours,
                    opsPredictionRetentionDays: settingsForm.value.opsPredictionRetentionDays,
                    opsAnalyzeDebounceMin: settingsForm.value.opsAnalyzeDebounceMin,
                    opsAnalyzeConcurrency: settingsForm.value.opsAnalyzeConcurrency,
                    opsVirusProcFp: settingsForm.value.opsVirusProcFp,
                    opsVirusLkmFp: settingsForm.value.opsVirusLkmFp,
                    opsVirusFilePattern: settingsForm.value.opsVirusFilePattern,
                    // 规范化：逐行 trim、丢空行；非法头名已在上面的校验里拦下（不会静默过滤）
                    widgetHttpHeaderAllowlist: normalizeHeaderAllowlist(settingsForm.value.widgetHttpHeaderAllowlist),
                })
            }
            if (currentTab === 'soul') {
                await $api.config.updateSystemConfig({
                    soulContent: settingsForm.value.soulContent,
                })
            }

            ElMessage.success('配置已保存')
            onClose()
            onSaved()
        } catch (error: any) {
            ElMessage.error(error?.msg || error?.message || '保存配置失败')
        } finally {
            loading?.close()
            saving.value = false
        }
    }

    watch(modelValue, async (newVal) => {
        if (newVal) {
            await fetchConfig()
        }
    })

    return {
        settingsForm,
        activeTab,
        saving,
        hasSettingsFooter,
        fetchConfig,
        saveSettings,
        applySettingsFormPatch,
    }
}
