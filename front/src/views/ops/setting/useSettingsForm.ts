import { ref, computed, watch, type Ref } from 'vue'
import { ElLoading, ElMessage } from 'element-plus'
import apiList from '@/api/apiList'

export type ChatModelOption = { code: string; vendor: string; label?: string }

export type EmbeddingVendor = { code: string; desc?: string; embeddingModel?: string }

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

export type SettingsForm = {
    modelVendor: string
    modelUrl: string
    modelName: string
    apiKey: string
    modelMultimodal: boolean
    embeddingVendor: string
    embeddingUrl: string
    embeddingModelName: string
    embeddingApiKey: string
    embeddingDimension: number
    systemId: string
    baseUrl: string
    reactMaxIterations: number
    sessionMinOriWindowSize: number
    sessionShortSize: number
    sessionMaxWindowToken: number
    reactMaxLoopToken: number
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
        embeddingVendor: 'server_remote',
        embeddingUrl: '',
        embeddingModelName: '',
        embeddingApiKey: '',
        embeddingDimension: 1024,
        systemId: '',
        baseUrl: '',
        reactMaxIterations: 100,
        sessionMinOriWindowSize: 3,
        sessionShortSize: 12,
        sessionMaxWindowToken: 10000,
        reactMaxLoopToken: 10000,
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
        opsAnalyzeDebounceMin: 30,
        opsAnalyzeConcurrency: 2,
        opsVirusProcFp: DEFAULT_OPS_VIRUS_PROC_FP,
        opsVirusLkmFp: DEFAULT_OPS_VIRUS_LKM_FP,
        opsVirusFilePattern: DEFAULT_OPS_VIRUS_FILE_PATTERN,
        soulContent: '',
    })

    const applySettingsFormPatch = (patch: Partial<SettingsForm>) => {
        Object.assign(settingsForm.value, patch)
    }

    const chatModels = ref<ChatModelOption[]>([])
    const activeTab = ref('system')
    const selectedChatModelKey = ref('server_remote:server_remote')
    const embeddingVendors = ref<EmbeddingVendor[]>([])
    const modelApiKeyConfigured = ref(false)
    const embeddingApiKeyConfigured = ref(false)
    const saving = ref(false)

    const isOpenAiVendor = computed(() => settingsForm.value.modelVendor === 'openai')
    const isServerRemoteVendor = computed(() => settingsForm.value.modelVendor === 'server_remote')
    const needsModelConfig = computed(() => !isServerRemoteVendor.value)
    const isOpenAiEmbeddingVendor = computed(() => settingsForm.value.embeddingVendor === 'openai')
    const isServerRemoteEmbeddingVendor = computed(() => settingsForm.value.embeddingVendor === 'server_remote')
    const needsEmbeddingConfig = computed(() => !isServerRemoteEmbeddingVendor.value)
    const hasSettingsFooter = computed(() => ['system', 'ops', 'soul', 'model'].includes(activeTab.value))

    const chatModelKey = (opt: ChatModelOption) => `${opt.vendor}:${opt.code}`

    const ensureCustomChatOption = (list: ChatModelOption[]) => {
        if (!list.some((x) => x.vendor === 'server_remote')) {
            list.unshift({ vendor: 'server_remote', code: 'server_remote', label: '远程服务接口' })
        }
        if (!list.some((x) => x.vendor === 'openai')) {
            list.push({ vendor: 'openai', code: 'openai', label: 'OpenAI 标准对话接口' })
        }
    }

    const cleanUrl = (url: string) => {
        if (!url) return ''
        return url.replace(/\/chat\/completions\/?$/, '').replace(/\/embeddings\/?$/, '').replace(/\/$/, '')
    }

    const syncSelectedChatModel = () => {
        if (!chatModels.value.length) return
        const targetKey = `${settingsForm.value.modelVendor}:${settingsForm.value.modelName || settingsForm.value.modelVendor}`
        const matched = chatModels.value.find((x) => chatModelKey(x) === targetKey)
        if (matched) {
            selectedChatModelKey.value = targetKey
        } else {
            const byVendor = chatModels.value.find((x) => x.vendor === settingsForm.value.modelVendor)
            selectedChatModelKey.value = byVendor ? chatModelKey(byVendor) : chatModelKey(chatModels.value[0])
        }
    }

    const loadChatModels = async () => {
        try {
            const res = await $api.config.getChatModels()
            const list = (res || []).map((m: any) => ({
                code: String(m.code ?? m.defaultModel ?? ''),
                vendor: String(m.vendor ?? ''),
                label: m.label ? String(m.label) : (m.desc ? String(m.desc) : undefined)
            }))
            ensureCustomChatOption(list)
            chatModels.value = list
        } catch (error) {
            chatModels.value = [
                { vendor: 'server_remote', code: 'server_remote', label: '远程服务接口' },
                { vendor: 'openai', code: 'openai', label: 'OpenAI 标准对话接口' }
            ]
        }
        syncSelectedChatModel()
    }

    const applySelectedChatModel = () => {
        const opt = chatModels.value.find((x) => chatModelKey(x) === selectedChatModelKey.value)
        if (!opt) return
        const oldVendor = settingsForm.value.modelVendor
        settingsForm.value.modelVendor = opt.vendor
        if (opt.vendor === 'server_remote') {
            if (oldVendor !== 'server_remote') {
                settingsForm.value.modelUrl = ''
                settingsForm.value.modelName = ''
            }
            return
        }
        if (opt.vendor === 'openai') {
            if (oldVendor !== 'openai') {
                settingsForm.value.modelUrl = ''
                settingsForm.value.modelName = ''
            }
            return
        }
        settingsForm.value.modelUrl = ''
        settingsForm.value.modelName = opt.code
    }

    const loadEmbeddingVendors = async () => {
        try {
            const res = await $api.config.getEmbeddingVendors()
            const list = (res || []).map((v: any) => ({
                code: String(v.code ?? ''),
                desc: v.desc ? String(v.desc) : undefined,
                embeddingModel: v.embeddingModel ? String(v.embeddingModel) : undefined
            }))
            if (!list.some((x: { code: string }) => x.code === 'server_remote')) {
                list.unshift({ code: 'server_remote', desc: '远程服务嵌入接口' })
            }
            if (!list.some((x: { code: string }) => x.code === 'openai')) {
                list.push({ code: 'openai', desc: 'OpenAI 标准嵌入接口' })
            }
            embeddingVendors.value = list
        } catch (error) {
            embeddingVendors.value = [
                { code: 'server_remote', desc: '远程服务嵌入接口' },
                { code: 'openai', desc: 'OpenAI 标准嵌入接口' }
            ]
        }
    }

    const applyEmbeddingVendor = () => {
        const opt = embeddingVendors.value.find((x) => x.code === settingsForm.value.embeddingVendor)
        if (!opt) return
        if (settingsForm.value.embeddingVendor === 'openai') {
            return
        }
        if (settingsForm.value.embeddingVendor === 'server_remote') {
            settingsForm.value.embeddingUrl = ''
            return
        }
        settingsForm.value.embeddingUrl = ''
        settingsForm.value.embeddingModelName = opt.embeddingModel || settingsForm.value.embeddingModelName
    }

    const fetchConfig = async () => {
        const res = await $api.config.getConfigList()
        if (res && Array.isArray(res)) {
            const configMap: Record<string, string> = {}
            res.forEach((item: any) => {
                configMap[item.configKey] = item.configValue
            })
            modelApiKeyConfigured.value = configMap['apiKey'] === '******'
            embeddingApiKeyConfigured.value = configMap['embeddingApiKey'] === '******'
            settingsForm.value = {
                modelVendor: configMap['modelVendor'] || 'server_remote',
                modelUrl: cleanUrl(configMap['modelUrl'] || ''),
                modelName: configMap['modelName'] || '',
                apiKey: configMap['apiKey'] === '******' ? '' : (configMap['apiKey'] || ''),
                modelMultimodal: configMap['modelMultimodal'] === 'true',
                embeddingVendor: configMap['embeddingVendor'] || 'server_remote',
                embeddingUrl: cleanUrl(configMap['embeddingModelUrl'] || ''),
                embeddingModelName: configMap['embeddingModelCode'] || '',
                embeddingApiKey: configMap['embeddingApiKey'] === '******' ? '' : (configMap['embeddingApiKey'] || ''),
                embeddingDimension: Number(configMap['embeddingDimension']) || 1024,
                systemId: configMap['systemId'] || '',
                baseUrl: configMap['baseUrl'] || '',
                reactMaxIterations: Number(configMap['reactMaxIterations']) || 100,
                sessionMinOriWindowSize: Number(configMap['sessionMinOriWindowSize']) || 3,
                sessionShortSize: Number(configMap['sessionShortSize']) || 12,
                sessionMaxWindowToken: Number(configMap['sessionMaxWindowToken']) || 10000,
                reactMaxLoopToken: Number(configMap['reactMaxLoopToken']) || 10000,
                serverUrl: configMap['serverUrl'] || '',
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
                opsAnalyzeDebounceMin: Number(configMap['opsAnalyzeDebounceMin']) || 30,
                opsAnalyzeConcurrency: Number(configMap['opsAnalyzeConcurrency']) || 2,
                opsVirusProcFp: configMap['opsVirusProcFp'] || DEFAULT_OPS_VIRUS_PROC_FP,
                opsVirusLkmFp: configMap['opsVirusLkmFp'] || DEFAULT_OPS_VIRUS_LKM_FP,
                opsVirusFilePattern: configMap['opsVirusFilePattern'] || DEFAULT_OPS_VIRUS_FILE_PATTERN,
                soulContent: configMap['soulContent'] || '',
            }
            syncSelectedChatModel()
            applyEmbeddingVendor()
        }
    }

    const saveSettings = async () => {
        if (saving.value) {
            return
        }
        let loading: ReturnType<typeof ElLoading.service> | null = null
        try {
            const currentTab = activeTab.value
            if (currentTab === 'model') {
                if (!selectedChatModelKey.value) {
                    ElMessage.warning('请选择对话模型')
                    return
                }
                if (isOpenAiVendor.value && !settingsForm.value.modelUrl.trim()) {
                    ElMessage.warning('请输入模型 API 地址')
                    return
                }
                if (needsModelConfig.value && !settingsForm.value.modelName.trim()) {
                    ElMessage.warning('请输入模型名称')
                    return
                }
                if (needsModelConfig.value && !settingsForm.value.apiKey.trim() && !modelApiKeyConfigured.value) {
                    ElMessage.warning('请输入 API Key')
                    return
                }
                if (isOpenAiEmbeddingVendor.value && !settingsForm.value.embeddingUrl.trim()) {
                    ElMessage.warning('请输入嵌入模型 API 地址')
                    return
                }
                if (needsEmbeddingConfig.value && !settingsForm.value.embeddingModelName.trim()) {
                    ElMessage.warning('请输入嵌入模型名称')
                    return
                }
                if (needsEmbeddingConfig.value && !settingsForm.value.embeddingApiKey.trim() && !embeddingApiKeyConfigured.value) {
                    ElMessage.warning('请输入嵌入模型 API Key')
                    return
                }
            }
            if (currentTab === 'system') {
                if (!settingsForm.value.sessionMinOriWindowSize || settingsForm.value.sessionMinOriWindowSize < 1) {
                    ElMessage.warning('会话历史窗口原始记录最小值必须大于 0')
                    return
                }
                if (!settingsForm.value.sessionShortSize || settingsForm.value.sessionShortSize < 1) {
                    ElMessage.warning('短期记忆会话个数必须大于 0')
                    return
                }
                if (!settingsForm.value.sessionMaxWindowToken || settingsForm.value.sessionMaxWindowToken < 1) {
                    ElMessage.warning('会话最大 Token 数必须大于 0')
                    return
                }
                if (!settingsForm.value.reactMaxLoopToken || settingsForm.value.reactMaxLoopToken < 1) {
                    ElMessage.warning('ReAct 循环最大 Token 数必须大于 0')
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
                    ElMessage.warning('URL 探测超时时间必须为 1-60 的整数')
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
                if (!isServerRemoteVendor.value) {
                    await $api.config.updateModelConfig({
                        modelVendor: settingsForm.value.modelVendor,
                        modelUrl: settingsForm.value.modelUrl,
                        modelName: settingsForm.value.modelName,
                        apiKey: settingsForm.value.apiKey,
                        modelMultimodal: settingsForm.value.modelMultimodal
                    })
                } else {
                    await $api.config.updateModelConfig({
                        modelVendor: settingsForm.value.modelVendor,
                        modelUrl: '',
                        modelName: '',
                        apiKey: ''
                    })
                }

                if (!isServerRemoteEmbeddingVendor.value) {
                    await $api.config.updateEmbeddingConfig({
                        vendor: settingsForm.value.embeddingVendor,
                        customUrl: settingsForm.value.embeddingUrl,
                        modelCode: settingsForm.value.embeddingModelName,
                        apiKey: settingsForm.value.embeddingApiKey,
                        dimension: Number(settingsForm.value.embeddingDimension) || 1024
                    })
                } else {
                    await $api.config.updateEmbeddingConfig({
                        vendor: settingsForm.value.embeddingVendor,
                        customUrl: '',
                        modelCode: '',
                        apiKey: '',
                        dimension: 1024
                    })
                }
            }

            if (currentTab === 'system') {
                await $api.config.updateSystemConfig({
                    baseUrl: settingsForm.value.baseUrl,
                    reactMaxIterations: settingsForm.value.reactMaxIterations,
                    sessionMinOriWindowSize: settingsForm.value.sessionMinOriWindowSize,
                    sessionShortSize: settingsForm.value.sessionShortSize,
                    sessionMaxWindowToken: settingsForm.value.sessionMaxWindowToken,
                    reactMaxLoopToken: settingsForm.value.reactMaxLoopToken,
                    serverUrl: settingsForm.value.serverUrl,
                    workspacePath: settingsForm.value.workspacePath,
                })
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
            await Promise.allSettled([loadChatModels(), loadEmbeddingVendors(), fetchConfig()])
        }
    })

    watch(selectedChatModelKey, () => {
        applySelectedChatModel()
    })

    watch(() => settingsForm.value.embeddingVendor, () => {
        applyEmbeddingVendor()
    })

    return {
        settingsForm,
        activeTab,
        chatModels,
        selectedChatModelKey,
        embeddingVendors,
        saving,
        hasSettingsFooter,
        fetchConfig,
        saveSettings,
        loadChatModels,
        loadEmbeddingVendors,
        applySettingsFormPatch,
    }
}
